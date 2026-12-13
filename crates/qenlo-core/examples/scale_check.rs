//! Exactness and speed at production-like scale, checked against an independent brute force.
//!
//! `cargo run -p qenlo-core --release --example scale_check -- <rows> <dimension> [queries]`
//! `... -- <rows> <dimension> <queries> <base.f32> <queries.f32>` uses real vectors instead
//! (little-endian f32, row-major; the first `rows` and `queries` rows are read).
//!
//! Builds a seeded synthetic corpus (clustered vectors, 1% exact duplicates so ties occur,
//! 1,000 users, timestamps = row index), ingests it, and for four filters (none, 10% time
//! range, one user, one user inside the time range) compares `CoreStore::search` and
//! `CoreStore::search_batch` with a brute force written here from the raw vectors in FP64.
//! The brute force shares no code with qenlo-core.
//!
//! A query passes when every hit satisfies the filter, no id repeats, the hit count is
//! min(k, eligible), each returned distance matches the true distance at that rank within
//! 1e-5, and each returned row's true distance is within 1e-6 of the k-th true distance
//! (so tie orders may differ). The process exits non-zero on any failure.
//!
//! Prints one JSON line per filter with ingest time, QPS, p50/p99 latency, the kernel the
//! scan reports, peak RSS, and the pass count.
use qenlo_core::{CoreStore, Mutation, Predicate, TimestampRange, cpu_distance_path_for};
use std::time::Instant;

const K: usize = 10;
const USERS: u64 = 1_000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    }
}

fn read_f32(path: &str, values: usize) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    assert!(
        bytes.len() >= values * 4,
        "{path} holds fewer than {values} floats"
    );
    bytes[..values * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&chunk| f32::from_le_bytes(chunk))
        .collect()
}

fn peak_rss_mib() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("VmHWM:"))
                .and_then(|line| line.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map_or(-1.0, |kib| kib / 1024.0)
}

/// Raw vectors: 256 cluster centres plus noise; every 100th row copies an earlier row.
fn corpus(rows: usize, dimension: usize) -> Vec<f32> {
    let mut rng = Rng(0x5eed_0000 ^ (rows as u64) ^ ((dimension as u64) << 32));
    let centres: Vec<f32> = (0..256 * dimension).map(|_| rng.unit()).collect();
    let mut data = vec![0.0f32; rows * dimension];
    for row in 0..rows {
        let out = row * dimension;
        if row >= 100 && row % 100 == 0 {
            let source = (rng.next() as usize % row) * dimension;
            data.copy_within(source..source + dimension, out);
            continue;
        }
        let centre = (rng.next() % 256) as usize * dimension;
        for column in 0..dimension {
            data[out + column] = centres[centre + column] + 0.35 * rng.unit();
        }
    }
    data
}

/// Written here, not taken from qenlo-core: lower bound inclusive, upper exclusive.
fn in_range(range: TimestampRange, timestamp: i64) -> bool {
    range.lower.is_none_or(|lower| timestamp >= lower)
        && range.upper.is_none_or(|upper| timestamp < upper)
}

fn user_of(row: usize) -> u64 {
    (row as u64).wrapping_mul(0x9e37_79b9) % USERS
}

/// Independent top-k: FP64 cosine distance over every eligible raw row, ties by id.
fn brute_force(
    data: &[f32],
    norms: &[f64],
    dimension: usize,
    query: &[f32],
    eligible: &[usize],
) -> Vec<(f64, u64)> {
    let qn = query
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt();
    let mut best: Vec<(f64, u64)> = Vec::with_capacity(K + 1);
    for &row in eligible {
        let r = &data[row * dimension..(row + 1) * dimension];
        let dot: f64 = query
            .iter()
            .zip(r)
            .map(|(&a, &b)| f64::from(a) * f64::from(b))
            .sum();
        let candidate = (1.0 - dot / (qn * norms[row]), row as u64);
        if best.len() < K || candidate < best[best.len() - 1] {
            let at = best.partition_point(|entry| *entry < candidate);
            best.insert(at, candidate);
            best.truncate(K);
        }
    }
    best
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rows: usize = args.get(1).map_or(100_000, |v| v.parse().unwrap());
    let dimension: usize = args.get(2).map_or(384, |v| v.parse().unwrap());
    let queries: usize = args.get(3).map_or(32, |v| v.parse().unwrap());

    let real = args.get(4).zip(args.get(5));
    let generated = Instant::now();
    let data = match real {
        Some((base, _)) => read_f32(base, rows * dimension),
        None => corpus(rows, dimension),
    };
    let norms: Vec<f64> = data
        .chunks_exact(dimension)
        .map(|r| r.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>().sqrt())
        .collect();
    let generate_s = generated.elapsed().as_secs_f64();

    let ingest = Instant::now();
    let mut store = CoreStore::new(dimension).unwrap();
    let batch_rows = (64 * 1024 * 1024 / (dimension * 4)).clamp(1, 65_536);
    for start in (0..rows).step_by(batch_rows) {
        let batch: Vec<Mutation> = (start..rows.min(start + batch_rows))
            // Cosine distance is undefined for an all-zero vector, which Qenlo rejects; real
            // datasets (GIST has a few) keep those rows out of both the store and the truth.
            .filter(|&row| norms[row] > 0.0)
            .map(|row| Mutation::Add {
                id: row as u64,
                user_id: user_of(row),
                timestamp: row as i64,
                vector: &data[row * dimension..(row + 1) * dimension],
            })
            .collect();
        store.apply_batch(&batch).unwrap();
    }
    let ingest_s = ingest.elapsed().as_secs_f64();

    // Queries: the dataset's own, or perturbed corpus rows so near neighbours exist.
    let mut rng = Rng(0xdead_beef ^ rows as u64);
    let query_data: Vec<f32> = if let Some((_, path)) = real {
        read_f32(path, queries * dimension)
    } else {
        (0..queries)
            .flat_map(|_| {
                let row = rng.next() as usize % rows;
                data[row * dimension..(row + 1) * dimension]
                    .iter()
                    .map(|&v| v + 0.05 * rng.unit())
                    .collect::<Vec<_>>()
            })
            .collect()
    };

    let (lo, hi) = (
        (rows / 3) as i64,
        (rows / 3 + rows / 10).max(rows / 3 + 1) as i64,
    );
    let user = user_of(rows / 2);
    let filters = [
        ("all", Predicate::ALL),
        (
            "time_10pct",
            Predicate::new(None, TimestampRange::new(Some(lo), Some(hi))),
        ),
        ("one_user", Predicate::new(Some(user), TimestampRange::ALL)),
        (
            "user_and_time",
            Predicate::new(Some(user), TimestampRange::new(Some(lo), Some(hi))),
        ),
    ];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut failures = 0usize;
    for (name, predicate) in filters {
        let eligible: Vec<usize> = (0..rows)
            .filter(|&row| {
                norms[row] > 0.0
                    && predicate.user_id.is_none_or(|u| u == user_of(row))
                    && in_range(predicate.timestamp, row as i64)
            })
            .collect();

        // Truth, computed in parallel over queries.
        let truth: Vec<Vec<(f64, u64)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    let (data, norms, eligible, query_data) =
                        (&data, &norms, &eligible, &query_data);
                    scope.spawn(move || {
                        (t..queries)
                            .step_by(threads)
                            .map(|q| {
                                let query = &query_data[q * dimension..(q + 1) * dimension];
                                (q, brute_force(data, norms, dimension, query, eligible))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let mut all: Vec<_> = handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect();
            all.sort_by_key(|(q, _)| *q);
            all.into_iter().map(|(_, t)| t).collect()
        });

        let check = |q: usize, hits: &[qenlo_core::SearchHit]| -> bool {
            let want = &truth[q];
            if hits.len() != want.len() {
                return false;
            }
            let query = &query_data[q * dimension..(q + 1) * dimension];
            let qn = query
                .iter()
                .map(|&v| f64::from(v).powi(2))
                .sum::<f64>()
                .sqrt();
            let kth = want.last().map_or(0.0, |w| w.0);
            let mut seen = std::collections::HashSet::new();
            hits.iter().zip(want).all(|(hit, &(true_distance, _))| {
                let row = hit.id as usize;
                if row >= rows
                    || !seen.insert(hit.id)
                    || !predicate.user_id.is_none_or(|u| u == user_of(row))
                    || !in_range(predicate.timestamp, row as i64)
                {
                    return false;
                }
                let r = &data[row * dimension..(row + 1) * dimension];
                let dot: f64 = query
                    .iter()
                    .zip(r)
                    .map(|(&a, &b)| f64::from(a) * f64::from(b))
                    .sum();
                let own = 1.0 - dot / (qn * norms[row]);
                (f64::from(hit.distance) - true_distance).abs() < 1e-5
                    && (f64::from(hit.distance) - own).abs() < 1e-5
                    && own <= kth + 1e-6
            })
        };

        for q in query_data.chunks_exact(dimension).take(4) {
            store.search(q, &predicate, K).unwrap(); // warm-up, untimed
        }
        let mut latencies = Vec::with_capacity(queries);
        let mut passed = 0usize;
        let started = Instant::now();
        let mut results = Vec::with_capacity(queries);
        for q in query_data.chunks_exact(dimension) {
            let t = Instant::now();
            results.push(store.search(q, &predicate, K).unwrap());
            latencies.push(t.elapsed().as_secs_f64() * 1e3);
        }
        let single_s = started.elapsed().as_secs_f64();
        for (q, output) in results.iter().enumerate() {
            passed += usize::from(check(q, &output.hits));
        }
        let started = Instant::now();
        let batch = store.search_batch(&query_data, &predicate, K).unwrap();
        let batch_s = started.elapsed().as_secs_f64();
        let mut batch_passed = 0usize;
        for (q, output) in batch.iter().enumerate() {
            batch_passed += usize::from(check(q, &output.hits));
        }
        failures += (queries - passed) + (queries - batch_passed);
        latencies.sort_by(f64::total_cmp);
        let pick =
            |f: f64| latencies[((latencies.len() as f64 * f) as usize).min(latencies.len() - 1)];
        println!(
            "{{\"rows\":{rows},\"dimension\":{dimension},\"filter\":\"{name}\",\"eligible\":{},\"kernel\":\"{:?}\",\"queries\":{queries},\"passed\":{passed},\"batch_passed\":{batch_passed},\"qps\":{:.1},\"p50_ms\":{:.3},\"p99_ms\":{:.3},\"batch_qps\":{:.1},\"generate_s\":{generate_s:.1},\"ingest_s\":{ingest_s:.2},\"ingest_rows_per_s\":{:.0},\"peak_rss_mib\":{:.0}}}",
            eligible.len(),
            cpu_distance_path_for(eligible.len(), dimension),
            queries as f64 / single_s,
            pick(0.5),
            pick(0.99),
            queries as f64 / batch_s,
            rows as f64 / ingest_s,
            peak_rss_mib(),
        );
    }
    if failures > 0 {
        eprintln!("{failures} query results did not match the brute force");
        std::process::exit(1);
    }
}
