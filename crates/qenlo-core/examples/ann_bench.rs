//! ann-benchmarks-style run of the native graph index.
//! usage: ann_bench <raw dir> <m> <ef_construction> <build threads> <rerank> <ef,ef,...>
//! Queries run one at a time on one thread (the ann-benchmarks protocol). Prints JSON lines.
use qenlo_core::graph::{GraphConfig, GraphIndex, Metric};
use std::time::Instant;

fn read_f32(p: &std::path::Path) -> Vec<f32> {
    let b = std::fs::read(p).unwrap();
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}
fn read_i32(p: &std::path::Path) -> Vec<i32> {
    let b = std::fs::read(p).unwrap();
    b.chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}
fn field(meta: &str, key: &str) -> String {
    let i = meta.find(&format!("\"{key}\"")).unwrap();
    let rest = &meta[i + key.len() + 3..];
    let rest = rest.trim_start_matches([':', ' ']);
    rest.split([',', '}'])
        .next()
        .unwrap()
        .trim()
        .trim_matches('"')
        .to_string()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&a[1]);
    let (m, efc, threads, rerank): (usize, usize, usize, usize) = (
        a[2].parse().unwrap(),
        a[3].parse().unwrap(),
        a[4].parse().unwrap(),
        a[5].parse().unwrap(),
    );
    let efs: Vec<usize> = a[6].split(',').map(|x| x.parse().unwrap()).collect();
    let meta = std::fs::read_to_string(dir.join("meta.json")).unwrap();
    let dim: usize = field(&meta, "dim").parse().unwrap();
    let metric = if field(&meta, "metric").contains("angular") {
        Metric::Cosine
    } else {
        Metric::L2
    };
    let base = read_f32(&dir.join("base.f32"));
    let query = read_f32(&dir.join("query.f32"));
    let gt = read_i32(&dir.join("gt.i32"));
    let nq = query.len() / dim;
    let t = Instant::now();
    let mut idx = GraphIndex::build(
        &base,
        dim,
        metric,
        GraphConfig {
            m,
            ef_construction: efc,
            threads,
            ..Default::default()
        },
    );
    let build_s = t.elapsed().as_secs_f64();
    idx.set_rerank(rerank);
    drop(base);
    let k = 10;
    for &ef in &efs {
        let mut lat = Vec::with_capacity(nq);
        let mut hits = 0usize;
        let t = Instant::now();
        for (qi, q) in query.chunks_exact(dim).enumerate() {
            let s = Instant::now();
            let r = idx.search(q, k, ef);
            lat.push(s.elapsed().as_secs_f64());
            let truth = &gt[qi * 100..qi * 100 + k];
            hits += r
                .iter()
                .filter(|x| truth.contains(&(x.index as i32)))
                .count();
        }
        let total = t.elapsed().as_secs_f64();
        lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "{{\"system\":\"qenlo-graph\",\"params\":\"M={m},efC={efc},ef={ef},rerank={rerank}\",\"ef\":{ef},\"recall\":{:.5},\"qps\":{:.1},\"p50_us\":{:.1},\"p99_us\":{:.1},\"build_s\":{:.2},\"build_threads\":{threads},\"mem_mb\":{:.1}}}",
            hits as f64 / (nq * k) as f64,
            nq as f64 / total,
            lat[nq / 2] * 1e6,
            lat[nq * 99 / 100] * 1e6,
            build_s,
            idx.memory_bytes() as f64 / 1e6
        );
    }
}
