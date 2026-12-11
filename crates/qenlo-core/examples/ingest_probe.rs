//! Where ingest time goes (GloVe-sized: 1.18M x 100).
use qenlo_core::{CoreStore, normalize_vector};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
fn main() {
    let (n, dim) = (1_183_514usize, 100usize);
    let mut x = 0x9e3779b97f4a7c15u64;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let data: Vec<f32> = (0..n * dim)
        .map(|_| (rnd() >> 40) as f32 / 16777216.0 - 0.5)
        .collect();
    let ts: Vec<i64> = (0..n).map(|_| (rnd() % 1_000_000_000) as i64).collect();
    let t = Instant::now();
    let mut s = CoreStore::new(dim).unwrap();
    for i in 0..n {
        s.add(
            i as u64,
            i as u64 % 1000,
            ts[i],
            &data[i * dim..(i + 1) * dim],
        )
        .unwrap();
    }
    println!("full add {:.2}s", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let mut s2 = CoreStore::new(dim).unwrap();
    for start in (0..n).step_by(65_536) {
        let b: Vec<qenlo_core::Mutation> = (start..n.min(start + 65_536))
            .map(|i| qenlo_core::Mutation::Add {
                id: i as u64,
                user_id: i as u64 % 1000,
                timestamp: ts[i],
                vector: &data[i * dim..(i + 1) * dim],
            })
            .collect();
        s2.apply_batch(&b).unwrap();
    }
    println!("apply_batch {:.2}s", t.elapsed().as_secs_f64());
    drop(s2);
    let t = Instant::now();
    let mut c = 0.0f32;
    for i in 0..n {
        c += normalize_vector(&data[i * dim..(i + 1) * dim], dim).unwrap()[0];
    }
    println!("normalize {:.2}s {c}", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let mut b = BTreeSet::new();
    for i in 0..n {
        b.insert((ts[i], i as u32));
    }
    println!("timestamp btree {:.2}s", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let mut m = BTreeMap::new();
    for i in 0..n {
        m.insert(i as u64, i as u32);
    }
    println!("id btree {:.2}s", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let mut u: BTreeMap<u64, BTreeSet<u32>> = BTreeMap::new();
    for i in 0..n {
        u.entry(i as u64 % 1000).or_default().insert(i as u32);
    }
    println!("user btree {:.2}s", t.elapsed().as_secs_f64());
}
