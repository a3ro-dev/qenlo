//! Where the time goes for a small filtered search (a few hundred eligible rows).
use qenlo_core::{CoreStore, ExactScan, Predicate, TimestampRange};
use std::time::Instant;
fn main() {
    let (n, dim, users) = (290_000usize, 256usize, 1000u64);
    let mut s = CoreStore::new(dim).unwrap();
    let mut x = 0x9e3779b97f4a7c15u64;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 40) as f32 / 16777216.0 - 0.5
    };
    let data: Vec<f32> = (0..n * dim).map(|_| rnd()).collect();
    for i in 0..n {
        s.add(
            i as u64,
            (i as u64 * 7919) % users,
            i as i64,
            &data[i * dim..(i + 1) * dim],
        )
        .unwrap();
    }
    for (label, pred) in [
        ("user", Predicate::new(Some(3), TimestampRange::ALL)),
        (
            "user+ts50",
            Predicate::new(Some(3), TimestampRange::new(Some(0), Some(n as i64 / 2))),
        ),
    ] {
        let reps = 20000;
        let t = Instant::now();
        let mut c = 0;
        for _ in 0..reps {
            c += s.filter(&pred).len();
        }
        let f = t.elapsed().as_secs_f64() / reps as f64 * 1e6;
        let q = &data[5 * dim..6 * dim];
        for scan in [ExactScan::Auto, ExactScan::Certified, ExactScan::Int8] {
            let t = Instant::now();
            for i in 0..reps {
                let q = &data[(i % 1000) * dim..(i % 1000 + 1) * dim];
                s.search_with_scan(q, &pred, 10, scan).unwrap();
            }
            let e = t.elapsed().as_secs_f64() / reps as f64 * 1e6;
            println!(
                "{label}: eligible {} filter {f:.2} us, search {scan:?} {e:.2} us",
                c / reps
            );
        }
        let _ = q;
    }
}
