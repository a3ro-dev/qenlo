//! Exact filtered search on a shared workload (bench/exact_prep.py), embedded, in-process.
//! usage: exact_bench <raw dir> <workload dir> <system label>
//! Prints one JSON line per (scenario, mode). Modes:
//!   1t   one query at a time, scan on one thread (ExactScan::Int8)
//!   auto one query at a time, Qenlo's default route (may split one scan over all cores)
//!   tput one client thread per hardware thread issuing queries concurrently, each scan
//!        single-threaded (QPS)
//!   batch every query in one search_batch call (all cores)
//! Each mode first runs 20 untimed warm-up queries, as the Python harness does for every other
//! system, and then repeats the query set until at least MIN_S seconds (default 1.0) have passed.
//! Recall is scored on the first pass.
use qenlo_core::{CoreStore, ExactScan, Mutation, Predicate, TimestampRange};
use std::time::Instant;

fn rd<T: Copy, const W: usize>(p: &std::path::Path, f: fn([u8; W]) -> T) -> Vec<T> {
    std::fs::read(p)
        .unwrap()
        .as_chunks::<W>()
        .0
        .iter()
        .map(|&c| f(c))
        .collect()
}
fn num(s: &str, key: &str) -> i64 {
    let i = s.find(&format!("\"{key}\"")).unwrap() + key.len() + 3;
    s[i..]
        .trim_start_matches([':', ' '])
        .split([',', '}', '\n'])
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (raw, wl) = (std::path::Path::new(&a[1]), std::path::Path::new(&a[2]));
    let w = std::fs::read_to_string(wl.join("workload.json")).unwrap();
    let (n, dim, nq) = (
        num(&w, "n") as usize,
        num(&w, "dim") as usize,
        num(&w, "nq") as usize,
    );
    let base: Vec<f32> = rd(&raw.join("base.f32"), f32::from_le_bytes);
    let query: Vec<f32> = rd(&wl.join("query.f32"), f32::from_le_bytes);
    let ts: Vec<i64> = rd(&wl.join("ts.i64"), i64::from_le_bytes);
    let user: Vec<i64> = rd(&wl.join("user.i64"), i64::from_le_bytes);
    let t = Instant::now();
    let mut store = CoreStore::new(dim).unwrap();
    // Bulk ingest through the batch API, 65,536 rows per atomic batch (others ingest in bulk too).
    for start in (0..n).step_by(65_536) {
        let batch: Vec<Mutation> = (start..n.min(start + 65_536))
            .map(|i| Mutation::Add {
                id: i as u64,
                user_id: user[i] as u64,
                timestamp: ts[i],
                vector: &base[i * dim..(i + 1) * dim],
            })
            .collect();
        store.apply_batch(&batch).unwrap();
    }
    let ingest = t.elapsed().as_secs_f64();

    let threads = std::thread::available_parallelism().map_or(1, |x| x.get());
    // scenarios
    let sc = &w[w.find("\"scenarios\"").unwrap()..];
    for block in sc.split('{').skip(1) {
        let name = block
            .split("\"name\": \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string();
        let u = num(block, "user");
        let (lo, hi) = (num(block, "ts_lo"), num(block, "ts_hi"));
        let eligible = num(block, "eligible");
        let pred = Predicate::new(
            (u >= 0).then_some(u as u64),
            TimestampRange::new(Some(lo), Some(hi)),
        );
        let gd: Vec<f64> = rd(&wl.join(format!("gd_{name}.f64")), f64::from_le_bytes);
        let score = |qi: usize, hits: &[qenlo_core::SearchHit]| -> (usize, bool) {
            // Tie-aware recall (ann-benchmarks style): a returned row counts when its true FP64
            // distance, recomputed here from the raw vectors, is within 1e-6 of the k-th true
            // distance. Datasets with duplicate vectors otherwise penalise valid tie orders.
            let kk = 10.min(eligible as usize);
            let q = &query[qi * dim..(qi + 1) * dim];
            let qn = q
                .iter()
                .map(|&v| f64::from(v) * f64::from(v))
                .sum::<f64>()
                .sqrt();
            // A hit counts only when it satisfies the scenario's filter and is not repeated, so a
            // broken filter cannot score wrong-user or out-of-range rows at the right distance.
            let mut seen = std::collections::HashSet::new();
            let valid: Vec<bool> = hits
                .iter()
                .map(|h| {
                    let i = h.id as usize;
                    i < n
                        && (u < 0 || user[i] == u)
                        && (lo..hi).contains(&ts[i])
                        && seen.insert(h.id)
                })
                .collect();
            let id_hits = hits
                .iter()
                .zip(&valid)
                .take(kk)
                .filter(|&(_, &ok)| ok)
                .map(|(h, _)| h)
                .filter(|h| {
                    let r = &base[h.id as usize * dim..(h.id as usize + 1) * dim];
                    let rn = r
                        .iter()
                        .map(|&v| f64::from(v) * f64::from(v))
                        .sum::<f64>()
                        .sqrt();
                    let dot = q
                        .iter()
                        .zip(r)
                        .map(|(&a, &b)| f64::from(a) * f64::from(b))
                        .sum::<f64>();
                    1.0 - dot / (qn * rn) <= gd[qi * 10 + kk - 1] + 1e-6
                })
                .count();
            // exact = same distances as the fp64 truth, position by position (ties may swap ids)
            let exact = hits.len() == 10.min(eligible as usize)
                && valid.iter().all(|&ok| ok)
                && hits
                    .iter()
                    .enumerate()
                    .all(|(j, h)| (f64::from(h.distance) - gd[qi * 10 + j]).abs() < 1e-5);
            (id_hits, exact)
        };
        let modes: Vec<&str> =
            std::env::var("MODES").map_or(vec!["1t", "auto", "tput", "batch"], |m| {
                m.split(',')
                    .map(|x| Box::leak(x.to_string().into_boxed_str()) as &str)
                    .collect()
            });
        for &mode in &modes {
            let scan = if mode == "auto" {
                ExactScan::Auto
            } else {
                ExactScan::Int8
            };
            for q in query.chunks_exact(dim).take(20) {
                store.search_with_scan(q, &pred, 10, scan).unwrap();
            }
            let (mut lat, mut hits, mut exact) = (Vec::new(), 0usize, 0usize);
            let mut results: Vec<(usize, Vec<qenlo_core::SearchHit>)> = Vec::with_capacity(nq);
            let min_s: f64 = std::env::var("MIN_S").map_or(1.0, |v| v.parse().unwrap());
            let mut done = 0usize;
            let t = Instant::now();
            loop {
                let pass: Vec<(usize, Vec<qenlo_core::SearchHit>)>;
                if mode == "batch" {
                    // One call with every query: Qenlo's batched exact search (all cores).
                    let out = store.search_batch(&query[..nq * dim], &pred, 10).unwrap();
                    pass = out
                        .into_iter()
                        .enumerate()
                        .map(|(qi, r)| (qi, r.hits))
                        .collect();
                } else if mode == "tput" {
                    let next = std::sync::atomic::AtomicUsize::new(0);
                    let res: Vec<Vec<(usize, Vec<qenlo_core::SearchHit>)>> =
                        std::thread::scope(|s| {
                            let hs: Vec<_> = (0..threads)
                                .map(|_| {
                                    s.spawn(|| {
                                        let mut mine = Vec::new();
                                        loop {
                                            let qi = next
                                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                            if qi >= nq {
                                                break;
                                            }
                                            let r = store
                                                .search_with_scan(
                                                    &query[qi * dim..(qi + 1) * dim],
                                                    &pred,
                                                    10,
                                                    scan,
                                                )
                                                .unwrap();
                                            mine.push((qi, r.hits));
                                        }
                                        mine
                                    })
                                })
                                .collect();
                            hs.into_iter().map(|h| h.join().unwrap()).collect()
                        });
                    pass = res.into_iter().flatten().collect();
                } else {
                    let mut one = Vec::with_capacity(nq);
                    for (qi, q) in query.chunks_exact(dim).take(nq).enumerate() {
                        let s = Instant::now();
                        let r = store.search_with_scan(q, &pred, 10, scan).unwrap();
                        lat.push(s.elapsed().as_secs_f64() * 1e3);
                        one.push((qi, r.hits));
                    }
                    pass = one;
                }
                if results.is_empty() {
                    results = pass;
                }
                done += nq;
                if t.elapsed().as_secs_f64() >= min_s {
                    break;
                }
            }
            // Recall is scored after the clock stops, as the Python harness does for other systems.
            let total = t.elapsed().as_secs_f64();
            for (qi, h) in &results {
                let (a, b) = score(*qi, h);
                hits += a;
                exact += b as usize;
            }
            lat.sort_by(f64::total_cmp);
            let p = |f: f64| {
                if lat.is_empty() {
                    -1.0
                } else {
                    lat[((lat.len() as f64 * f) as usize).min(lat.len() - 1)]
                }
            };
            println!(
                "{{\"system\":\"{}\",\"scenario\":\"{name}\",\"eligible\":{eligible},\"mode\":\"{mode}\",\"qps\":{:.1},\"p50_ms\":{:.3},\"p99_ms\":{:.3},\"recall\":{:.4},\"exact_frac\":{:.4},\"ingest_s\":{ingest:.2}}}",
                a[3],
                done as f64 / total,
                p(0.5),
                p(0.99),
                // With nothing eligible there is nothing to find: report full recall, not NaN.
                if eligible > 0 {
                    hits as f64 / (nq * 10.min(eligible as usize)) as f64
                } else {
                    1.0
                },
                exact as f64 / nq as f64
            );
        }
    }
}
