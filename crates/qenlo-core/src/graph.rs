//! Native approximate nearest-neighbour index: a hierarchical navigable small-world graph
//! (HNSW, Malkov & Yashunin 2018) whose bottom layer is searched with 8-bit scalar codes and
//! whose final candidates are re-ranked with the exact FP32 distance.
//!
//! Design, and why:
//! - Build uses exact FP32 distances and the HNSW neighbour-selection heuristic, in parallel
//!   (one lock per node, like hnswlib), so graph quality matches the reference algorithm.
//! - After build the bottom layer is frozen into one contiguous block per node:
//!   `[degree][neighbours ...][u8 codes ...]`, so one node visit touches one or two cache-line
//!   runs instead of three scattered arrays.
//! - Traversal uses symmetric uint8 codes with one global step and a per-dimension offset.
//!   For L2 the offsets cancel, so the distance is `step^2 * sum((q_i - c_i)^2)` in integer
//!   arithmetic (32 dimensions per handful of AVX2 instructions) and reads a quarter of the
//!   bytes of FP32.
//! - The best `max(k, rerank)` traversal candidates are re-ranked with exact FP32 L2, so the
//!   returned distances are exact.
//! - Cosine / inner product on unit vectors is served by the L2 path (`|q - x|^2 = 2 - 2 q.x`).
//!
//! The module has no dependencies outside `std`.

use std::cell::RefCell;
use std::collections::BinaryHeap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

/// Distance the index ranks by.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Metric {
    /// Squared Euclidean distance.
    L2,
    /// Cosine similarity; vectors are normalised on insert and the reported distance is
    /// `1 - cosine`.
    Cosine,
}

/// Build parameters.
#[derive(Clone, Copy, Debug)]
pub struct GraphConfig {
    /// Out-degree on the upper layers; the bottom layer keeps `2 * m`.
    pub m: usize,
    /// Beam width while inserting.
    pub ef_construction: usize,
    /// Build threads (0 means all available cores).
    pub threads: usize,
    /// RNG seed for level assignment.
    pub seed: u64,
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self {
            m: 16,
            ef_construction: 200,
            threads: 0,
            seed: 0x5eed_9e17,
        }
    }
}

/// One search answer: position of the vector in insertion order and its exact distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbor {
    pub index: u32,
    pub distance: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct Cand {
    dist: f32,
    id: u32,
}
impl Eq for Cand {}
impl PartialOrd for Cand {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Cand {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.dist
            .total_cmp(&other.dist)
            .then_with(|| self.id.cmp(&other.id))
    }
}
/// Min-heap wrapper.
#[derive(Clone, Copy, PartialEq, Eq)]
struct MinCand(Cand);
impl PartialOrd for MinCand {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for MinCand {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.cmp(&self.0)
    }
}

/// Frozen, searchable index.
pub struct GraphIndex {
    metric: Metric,
    dim: usize,
    len: usize,
    /// FP32 vectors (normalised for cosine), row-major.
    vectors: Vec<f32>,
    // ---- bottom layer: one block of `block` bytes per node -------------------------------
    block: usize,
    max_degree0: usize,
    code_offset: usize,
    code_len: usize,
    layer0: Vec<u8>,
    // ---- quantiser ---------------------------------------------------------------------
    q_min: Vec<f32>,
    q_inv_step: f32,
    q_step2: f32,
    // ---- upper layers --------------------------------------------------------------------
    /// For nodes with level >= 1: neighbour lists per level (index 0 is level 1).
    upper: Vec<Vec<Vec<u32>>>,
    /// node -> slot in `upper` (u32::MAX for level-0-only nodes).
    upper_slot: Vec<u32>,
    entry: u32,
    max_level: usize,
    /// Default number of traversal candidates re-ranked exactly.
    rerank: usize,
    kern: Kernels,
}

thread_local! {
    static VISITED: RefCell<(Vec<u16>, u16)> = const { RefCell::new((Vec::new(), 0)) };
}

fn with_visited<R>(n: usize, f: impl FnOnce(&mut [u16], u16) -> R) -> R {
    VISITED.with(|cell| {
        let mut guard = cell.borrow_mut();
        let (marks, epoch) = &mut *guard;
        if marks.len() < n {
            marks.clear();
            marks.resize(n, 0);
            *epoch = 0;
        }
        *epoch = epoch.wrapping_add(1);
        if *epoch == 0 {
            marks.iter_mut().for_each(|m| *m = 0);
            *epoch = 1;
        }
        let e = *epoch;
        f(&mut marks[..n], e)
    })
}

struct SplitMix(u64);
impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn uniform(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
}

// ------------------------------------------------------------------------------------------
// distance kernels
// ------------------------------------------------------------------------------------------

#[inline]
fn l2_scalar(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn l2_avx2(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let n = a.len();
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    let mut i = 0;
    // SAFETY: loads stay inside the slices (bounds checked by the loop conditions).
    unsafe {
        while i + 16 <= n {
            let d0 = _mm256_sub_ps(
                _mm256_loadu_ps(a.as_ptr().add(i)),
                _mm256_loadu_ps(b.as_ptr().add(i)),
            );
            let d1 = _mm256_sub_ps(
                _mm256_loadu_ps(a.as_ptr().add(i + 8)),
                _mm256_loadu_ps(b.as_ptr().add(i + 8)),
            );
            acc0 = _mm256_fmadd_ps(d0, d0, acc0);
            acc1 = _mm256_fmadd_ps(d1, d1, acc1);
            i += 16;
        }
        if i + 8 <= n {
            let d0 = _mm256_sub_ps(
                _mm256_loadu_ps(a.as_ptr().add(i)),
                _mm256_loadu_ps(b.as_ptr().add(i)),
            );
            acc0 = _mm256_fmadd_ps(d0, d0, acc0);
            i += 8;
        }
        let acc = _mm256_add_ps(acc0, acc1);
        let hi = _mm256_extractf128_ps::<1>(acc);
        let s = _mm_add_ps(_mm256_castps256_ps128(acc), hi);
        let s = _mm_add_ps(s, _mm_movehl_ps(s, s));
        let s = _mm_add_ss(s, _mm_shuffle_ps::<0x55>(s, s));
        _mm_cvtss_f32(s) + l2_scalar(&a[i..], &b[i..])
    }
}

/// Sum of squared differences of two equal-length u8 code runs, length a multiple of 32.
#[inline]
fn sq_u8_scalar(a: &[u8], b: &[u8]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = i32::from(x) - i32::from(y);
            (d * d) as u32
        })
        .sum()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn sq_u8_avx2(a: *const u8, b: *const u8, len: usize) -> u32 {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let mut acc = _mm256_setzero_si256();
    let mut i = 0;
    // SAFETY: caller guarantees `len` readable bytes at both pointers, len % 32 == 0.
    unsafe {
        while i < len {
            let x = _mm256_loadu_si256(a.add(i) as *const __m256i);
            let y = _mm256_loadu_si256(b.add(i) as *const __m256i);
            let d = _mm256_or_si256(_mm256_subs_epu8(x, y), _mm256_subs_epu8(y, x));
            let lo = _mm256_unpacklo_epi8(d, zero);
            let hi = _mm256_unpackhi_epi8(d, zero);
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(lo, lo));
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(hi, hi));
            i += 32;
        }
        let s = _mm_add_epi32(
            _mm256_castsi256_si128(acc),
            _mm256_extracti128_si256::<1>(acc),
        );
        let s = _mm_add_epi32(s, _mm_shuffle_epi32::<0b01_00_11_10>(s));
        let s = _mm_add_epi32(s, _mm_shuffle_epi32::<0b10_11_00_01>(s));
        _mm_cvtsi128_si32(s) as u32
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn l2_avx512(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let n = a.len();
    let mut acc0 = _mm512_setzero_ps();
    let mut acc1 = _mm512_setzero_ps();
    let mut i = 0;
    // SAFETY: full loads stay in bounds; the tail uses a masked load.
    unsafe {
        while i + 32 <= n {
            let d0 = _mm512_sub_ps(
                _mm512_loadu_ps(a.as_ptr().add(i)),
                _mm512_loadu_ps(b.as_ptr().add(i)),
            );
            let d1 = _mm512_sub_ps(
                _mm512_loadu_ps(a.as_ptr().add(i + 16)),
                _mm512_loadu_ps(b.as_ptr().add(i + 16)),
            );
            acc0 = _mm512_fmadd_ps(d0, d0, acc0);
            acc1 = _mm512_fmadd_ps(d1, d1, acc1);
            i += 32;
        }
        while i < n {
            let left = (n - i).min(16);
            let mask: __mmask16 = if left == 16 {
                0xFFFF
            } else {
                (1u16 << left) - 1
            };
            let d0 = _mm512_sub_ps(
                _mm512_maskz_loadu_ps(mask, a.as_ptr().add(i)),
                _mm512_maskz_loadu_ps(mask, b.as_ptr().add(i)),
            );
            acc0 = _mm512_fmadd_ps(d0, d0, acc0);
            i += left;
        }
        _mm512_reduce_add_ps(_mm512_add_ps(acc0, acc1))
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn sq_u8_avx512(a: *const u8, b: *const u8, len: usize) -> u32 {
    use std::arch::x86_64::*;
    let mut acc = _mm512_setzero_si512();
    let mut i = 0;
    // SAFETY: caller guarantees `len` readable bytes, len % 32 == 0.
    unsafe {
        while i + 64 <= len {
            let x = _mm512_loadu_si512(a.add(i) as *const _);
            let y = _mm512_loadu_si512(b.add(i) as *const _);
            let d = _mm512_or_si512(_mm512_subs_epu8(x, y), _mm512_subs_epu8(y, x));
            let lo = _mm512_unpacklo_epi8(d, _mm512_setzero_si512());
            let hi = _mm512_unpackhi_epi8(d, _mm512_setzero_si512());
            acc = _mm512_add_epi32(acc, _mm512_madd_epi16(lo, lo));
            acc = _mm512_add_epi32(acc, _mm512_madd_epi16(hi, hi));
            i += 64;
        }
        let mut total = _mm512_reduce_add_epi32(acc) as u32;
        if i < len {
            total += sq_u8_avx2(a.add(i), b.add(i), len - i);
        }
        total
    }
}

#[derive(Clone, Copy)]
struct Kernels {
    avx2: bool,
    avx512: bool,
}

impl Kernels {
    fn detect() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            let avx2 =
                std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma");
            Self {
                avx2,
                avx512: avx2
                    && std::is_x86_feature_detected!("avx512f")
                    && std::is_x86_feature_detected!("avx512bw")
                    && std::env::var_os("QENLO_NO_AVX512").is_none(),
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            Self {
                avx2: false,
                avx512: false,
            }
        }
    }
    #[inline(always)]
    fn l2(self, a: &[f32], b: &[f32]) -> f32 {
        #[cfg(target_arch = "x86_64")]
        if self.avx512 {
            // SAFETY: feature checked at detect time.
            return unsafe { l2_avx512(a, b) };
        }
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: feature checked at detect time.
            return unsafe { l2_avx2(a, b) };
        }
        l2_scalar(a, b)
    }
    #[inline(always)]
    fn sq_u8(self, a: &[u8], b: &[u8]) -> u32 {
        debug_assert_eq!(a.len(), b.len());
        #[cfg(target_arch = "x86_64")]
        if self.avx512 {
            // SAFETY: feature checked; code runs are padded to multiples of 32.
            return unsafe { sq_u8_avx512(a.as_ptr(), b.as_ptr(), a.len()) };
        }
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: feature checked; code runs are padded to multiples of 32.
            return unsafe { sq_u8_avx2(a.as_ptr(), b.as_ptr(), a.len()) };
        }
        sq_u8_scalar(a, b)
    }
}

#[inline(always)]
fn prefetch(ptr: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: prefetch never faults.
    unsafe {
        std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(ptr as *const i8);
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = ptr;
}

// ------------------------------------------------------------------------------------------
// build
// ------------------------------------------------------------------------------------------

struct BuildNode {
    /// links[l] = neighbours on level l.
    links: Vec<Vec<u32>>,
}

struct Builder<'a> {
    dim: usize,
    vectors: &'a [f32],
    nodes: Vec<Mutex<BuildNode>>,
    levels: Vec<u8>,
    m: usize,
    m0: usize,
    ef_c: usize,
    entry: Mutex<(u32, usize, bool)>, // entry, max level, initialised
    k: Kernels,
}

impl Builder<'_> {
    #[inline]
    fn vec(&self, i: u32) -> &[f32] {
        let i = i as usize;
        &self.vectors[i * self.dim..(i + 1) * self.dim]
    }
    #[inline]
    fn dist(&self, a: &[f32], b: u32) -> f32 {
        self.k.l2(a, self.vec(b))
    }

    fn greedy(
        &self,
        q: &[f32],
        mut cur: u32,
        mut cur_d: f32,
        level: usize,
        nb: &mut Vec<u32>,
    ) -> (u32, f32) {
        loop {
            let mut changed = false;
            nb.clear();
            {
                let g = self.nodes[cur as usize].lock().unwrap();
                if let Some(l) = g.links.get(level) {
                    nb.extend_from_slice(l);
                }
            }
            for &n in nb.iter() {
                let d = self.dist(q, n);
                if d < cur_d {
                    cur_d = d;
                    cur = n;
                    changed = true;
                }
            }
            if !changed {
                return (cur, cur_d);
            }
        }
    }

    fn search_layer(
        &self,
        q: &[f32],
        ep: Cand,
        ef: usize,
        level: usize,
        scratch: &mut Vec<u32>,
    ) -> Vec<Cand> {
        with_visited(self.nodes.len(), |marks, epoch| {
            let mut cands = BinaryHeap::with_capacity(ef * 2);
            let mut best: BinaryHeap<Cand> = BinaryHeap::with_capacity(ef + 1);
            marks[ep.id as usize] = epoch;
            cands.push(MinCand(ep));
            best.push(ep);
            while let Some(MinCand(c)) = cands.pop() {
                if best.len() >= ef && c.dist > best.peek().unwrap().dist {
                    break;
                }
                scratch.clear();
                {
                    let g = self.nodes[c.id as usize].lock().unwrap();
                    if let Some(l) = g.links.get(level) {
                        scratch.extend_from_slice(l);
                    }
                }
                for &n in scratch.iter() {
                    if marks[n as usize] == epoch {
                        continue;
                    }
                    marks[n as usize] = epoch;
                    let d = self.dist(q, n);
                    if best.len() < ef || d < best.peek().unwrap().dist {
                        cands.push(MinCand(Cand { dist: d, id: n }));
                        best.push(Cand { dist: d, id: n });
                        if best.len() > ef {
                            best.pop();
                        }
                    }
                }
            }
            let mut out = best.into_vec();
            out.sort_unstable();
            out
        })
    }

    /// HNSW heuristic (Algorithm 4): keep a candidate only if it is closer to the query than
    /// to every neighbour already kept. Input sorted ascending.
    fn select(&self, sorted: &[Cand], m: usize) -> Vec<u32> {
        if sorted.len() <= m {
            return sorted.iter().map(|c| c.id).collect();
        }
        let mut kept: Vec<Cand> = Vec::with_capacity(m);
        for &c in sorted {
            if kept.len() >= m {
                break;
            }
            let cv = self.vec(c.id);
            if kept.iter().all(|k| self.dist(cv, k.id) > c.dist) {
                kept.push(c);
            }
        }
        kept.into_iter().map(|c| c.id).collect()
    }

    fn insert(&self, id: u32, scratch: &mut Vec<u32>) {
        let level = self.levels[id as usize] as usize;
        let q = self.vec(id);
        let (mut ep, max_level) = {
            let mut e = self.entry.lock().unwrap();
            if !e.2 {
                *e = (id, level, true);
                return;
            }
            (e.0, e.1)
        };
        let mut ep_d = self.dist(q, ep);
        for l in (level + 1..=max_level).rev() {
            (ep, ep_d) = self.greedy(q, ep, ep_d, l, scratch);
        }
        let mut entry_cand = Cand { dist: ep_d, id: ep };
        for l in (0..=level.min(max_level)).rev() {
            let found = self.search_layer(q, entry_cand, self.ef_c, l, scratch);
            let cap = if l == 0 { self.m0 } else { self.m };
            let chosen = self.select(&found, self.m);
            {
                let mut g = self.nodes[id as usize].lock().unwrap();
                g.links[l] = chosen.clone();
            }
            for &n in &chosen {
                let mut g = self.nodes[n as usize].lock().unwrap();
                let list = &mut g.links[l];
                if list.contains(&id) {
                    continue;
                }
                if list.len() < cap {
                    list.push(id);
                } else {
                    let nv = self.vec(n);
                    let mut all: Vec<Cand> = list
                        .iter()
                        .map(|&x| Cand {
                            dist: self.dist(nv, x),
                            id: x,
                        })
                        .collect();
                    all.push(Cand {
                        dist: self.dist(nv, id),
                        id,
                    });
                    all.sort_unstable();
                    *list = self.select(&all, cap);
                }
            }
            entry_cand = found[0];
        }
        if level > max_level {
            let mut e = self.entry.lock().unwrap();
            if level > e.1 {
                *e = (id, level, true);
            }
        }
    }
}

impl GraphIndex {
    /// Build an index over `data` (row-major, `data.len() / dim` rows).
    pub fn build(data: &[f32], dim: usize, metric: Metric, config: GraphConfig) -> Self {
        assert!(
            dim > 0 && data.len().is_multiple_of(dim),
            "data length must be a multiple of dim"
        );
        let n = data.len() / dim;
        assert!(n < u32::MAX as usize);
        let mut vectors = data.to_vec();
        if metric == Metric::Cosine {
            for row in vectors.chunks_exact_mut(dim) {
                let norm = row.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    row.iter_mut().for_each(|x| *x /= norm);
                }
            }
        }
        let m = config.m.max(2);
        let m0 = 2 * m;
        let ml = 1.0 / (m as f64).ln();
        let mut rng = SplitMix(config.seed);
        let levels: Vec<u8> = (0..n)
            .map(|_| ((-rng.uniform().ln() * ml).floor() as usize).min(15) as u8)
            .collect();
        let nodes: Vec<Mutex<BuildNode>> = levels
            .iter()
            .map(|&l| {
                Mutex::new(BuildNode {
                    links: (0..=l as usize)
                        .map(|lv| Vec::with_capacity(if lv == 0 { m0 } else { m }))
                        .collect(),
                })
            })
            .collect();
        let builder = Builder {
            dim,
            vectors: &vectors,
            nodes,
            levels,
            m,
            m0,
            ef_c: config.ef_construction.max(m),
            entry: Mutex::new((0, 0, false)),
            k: Kernels::detect(),
        };
        let _ = &builder.k;
        let threads = if config.threads == 0 {
            std::thread::available_parallelism()
                .map(|x| x.get())
                .unwrap_or(1)
        } else {
            config.threads
        };
        if n > 0 {
            // Insert the first node alone so every thread has an entry point.
            builder.insert(0, &mut Vec::new());
            let next = AtomicUsize::new(1);
            std::thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| {
                        let mut scratch = Vec::new();
                        loop {
                            let start = next.fetch_add(64, AtomicOrdering::Relaxed);
                            if start >= n {
                                break;
                            }
                            for i in start..(start + 64).min(n) {
                                builder.insert(i as u32, &mut scratch);
                            }
                        }
                    });
                }
            });
        }
        let (entry, max_level, _) = *builder.entry.lock().unwrap();
        let levels = builder.levels;
        let nodes: Vec<BuildNode> = builder
            .nodes
            .into_iter()
            .map(|x| x.into_inner().unwrap())
            .collect();
        Self::freeze(vectors, dim, metric, m0, nodes, &levels, entry, max_level)
    }

    #[allow(clippy::too_many_arguments)]
    fn freeze(
        vectors: Vec<f32>,
        dim: usize,
        metric: Metric,
        m0: usize,
        nodes: Vec<BuildNode>,
        levels: &[u8],
        entry: u32,
        max_level: usize,
    ) -> Self {
        let n = nodes.len();
        // Quantiser: per-dimension offset, one global step over the widest dimension.
        let mut q_min = vec![f32::INFINITY; dim];
        let mut q_max = vec![f32::NEG_INFINITY; dim];
        for row in vectors.chunks_exact(dim) {
            for (d, &x) in row.iter().enumerate() {
                q_min[d] = q_min[d].min(x);
                q_max[d] = q_max[d].max(x);
            }
        }
        if n == 0 {
            q_min.iter_mut().for_each(|x| *x = 0.0);
            q_max.iter_mut().for_each(|x| *x = 1.0);
        }
        let range = q_min
            .iter()
            .zip(&q_max)
            .map(|(a, b)| b - a)
            .fold(0.0f32, f32::max)
            .max(f32::MIN_POSITIVE);
        let step = range / 255.0;
        let code_len = dim.div_ceil(32) * 32;
        let header = 4 + 4 * m0;
        let code_offset = header.div_ceil(32) * 32;
        let block = (code_offset + code_len).div_ceil(64) * 64;
        let mut layer0 = vec![0u8; block * n];
        let mut upper = Vec::new();
        let mut upper_slot = vec![u32::MAX; n];
        let inv = 1.0 / step;
        for (i, node) in nodes.into_iter().enumerate() {
            let b = &mut layer0[i * block..(i + 1) * block];
            let l0 = &node.links[0];
            b[0..4].copy_from_slice(&(l0.len() as u32).to_le_bytes());
            for (j, &nb) in l0.iter().enumerate() {
                b[4 + 4 * j..8 + 4 * j].copy_from_slice(&nb.to_le_bytes());
            }
            let row = &vectors[i * dim..(i + 1) * dim];
            for (d, &x) in row.iter().enumerate() {
                b[code_offset + d] = ((x - q_min[d]) * inv).round().clamp(0.0, 255.0) as u8;
            }
            if levels[i] > 0 {
                upper_slot[i] = upper.len() as u32;
                upper.push(node.links.into_iter().skip(1).collect());
            }
        }
        Self {
            metric,
            dim,
            len: n,
            vectors,
            block,
            max_degree0: m0,
            code_offset,
            code_len,
            layer0,
            q_min,
            q_inv_step: inv,
            q_step2: step * step,
            upper,
            upper_slot,
            entry,
            max_level,
            rerank: 0,
            kern: Kernels::detect(),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn dimension(&self) -> usize {
        self.dim
    }
    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// Bytes held by the index (vectors, graph, codes).
    pub fn memory_bytes(&self) -> usize {
        self.vectors.len() * 4
            + self.layer0.len()
            + self.q_min.len() * 4
            + self
                .upper
                .iter()
                .map(|l| l.iter().map(|v| v.len() * 4 + 24).sum::<usize>() + 24)
                .sum::<usize>()
            + self.upper_slot.len() * 4
    }

    /// Set how many traversal candidates are re-ranked exactly (0 = all `ef`).
    pub fn set_rerank(&mut self, rerank: usize) {
        self.rerank = rerank;
    }

    #[inline(always)]
    fn node_block(&self, i: u32) -> &[u8] {
        let i = i as usize;
        &self.layer0[i * self.block..(i + 1) * self.block]
    }

    fn prepare_query(&self, query: &[f32]) -> (Vec<f32>, Vec<u8>) {
        assert_eq!(query.len(), self.dim, "query dimension mismatch");
        let mut q = query.to_vec();
        if self.metric == Metric::Cosine {
            let norm = q.iter().map(|x| x * x).sum::<f32>().sqrt();
            if norm > 0.0 {
                q.iter_mut().for_each(|x| *x /= norm);
            }
        }
        let mut code = vec![0u8; self.code_len];
        for (d, &x) in q.iter().enumerate() {
            code[d] = ((x - self.q_min[d]) * self.q_inv_step)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
        (q, code)
    }

    /// k nearest neighbours with beam width `ef` (>= k).
    pub fn search(&self, query: &[f32], k: usize, ef: usize) -> Vec<Neighbor> {
        if self.len == 0 || k == 0 {
            return Vec::new();
        }
        let kern = self.kern;
        let (q, qcode) = self.prepare_query(query);
        let ef = ef.max(k);
        // Upper layers: greedy descent with exact distances.
        let mut cur = self.entry;
        let mut cur_d = kern.l2(&q, self.vector(cur));
        for level in (1..=self.max_level).rev() {
            loop {
                let mut changed = false;
                let slot = self.upper_slot[cur as usize];
                if slot == u32::MAX {
                    break;
                }
                let lists = &self.upper[slot as usize];
                if level > lists.len() {
                    break;
                }
                for &n in &lists[level - 1] {
                    let d = kern.l2(&q, self.vector(n));
                    if d < cur_d {
                        cur_d = d;
                        cur = n;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        // Bottom layer on codes, with a sorted linear candidate pool (NSG-style): the pool holds
        // the best `ef` seen so far, each with an "expanded" bit, and the walk always expands the
        // closest unexpanded entry. Cheaper than two binary heaps for ef in the hundreds.
        let code_at = |id: u32| -> *const u8 {
            self.layer0
                .as_ptr()
                .wrapping_add(id as usize * self.block + self.code_offset)
        };
        let code_dist = |id: u32| -> f32 {
            let b = self.node_block(id);
            kern.sq_u8(
                &b[self.code_offset..self.code_offset + self.code_len],
                &qcode,
            ) as f32
        };
        let lines = self.code_len.div_ceil(64);
        let found = with_visited(self.len, |marks, epoch| {
            let mut pool: Vec<(f32, u32)> = Vec::with_capacity(ef + 1);
            const DONE: u32 = 1 << 31;
            marks[cur as usize] = epoch;
            pool.push((code_dist(cur), cur));
            let mut next = 0usize;
            let mut fresh: [u32; 256] = [0; 256];
            while next < pool.len() {
                let id = pool[next].1;
                pool[next].1 |= DONE;
                let b = self.node_block(id);
                let deg = (u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).min(256);
                // Collect unvisited neighbours and prefetch their codes before touching any.
                let mut nf = 0;
                for j in 0..deg {
                    let n = u32::from_le_bytes([
                        b[4 + 4 * j],
                        b[5 + 4 * j],
                        b[6 + 4 * j],
                        b[7 + 4 * j],
                    ]);
                    if marks[n as usize] != epoch {
                        marks[n as usize] = epoch;
                        fresh[nf] = n;
                        nf += 1;
                        let p = code_at(n);
                        for l in 0..lines {
                            prefetch(p.wrapping_add(64 * l));
                        }
                    }
                }
                let mut lowest = usize::MAX;
                for &n in &fresh[..nf] {
                    let d = code_dist(n);
                    if pool.len() == ef && d >= pool[ef - 1].0 {
                        continue;
                    }
                    let pos = pool.partition_point(|e| e.0 <= d);
                    if pool.len() == ef {
                        pool.pop();
                    }
                    pool.insert(pos, (d, n));
                    lowest = lowest.min(pos);
                }
                // Advance to the closest unexpanded entry.
                next = if lowest <= next { lowest } else { next + 1 };
                while next < pool.len() && pool[next].1 & DONE != 0 {
                    next += 1;
                }
                if next < pool.len() {
                    let nid = pool[next].1 as usize;
                    prefetch(self.layer0.as_ptr().wrapping_add(nid * self.block));
                }
            }
            pool.into_iter()
                .map(|(d, id)| Cand {
                    dist: d,
                    id: id & !DONE,
                })
                .collect::<Vec<_>>()
        });
        // Exact re-rank.
        let mut found = found;
        found.sort_unstable();
        let take = if self.rerank == 0 {
            found.len()
        } else {
            self.rerank.max(k).min(found.len())
        };
        let mut exact: Vec<Neighbor> = found[..take]
            .iter()
            .map(|c| Neighbor {
                index: c.id,
                distance: kern.l2(&q, self.vector(c.id)),
            })
            .collect();
        exact.sort_unstable_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.index.cmp(&b.index))
        });
        exact.truncate(k);
        if self.metric == Metric::Cosine {
            for e in &mut exact {
                e.distance *= 0.5; // |q-x|^2 / 2 = 1 - cos
            }
        }
        exact
    }

    #[inline(always)]
    fn vector(&self, i: u32) -> &[f32] {
        let i = i as usize;
        &self.vectors[i * self.dim..(i + 1) * self.dim]
    }

    /// Exact brute-force k-NN (for ground truth and tests).
    pub fn exact(&self, query: &[f32], k: usize) -> Vec<Neighbor> {
        let kern = self.kern;
        let (q, _) = self.prepare_query(query);
        let mut heap: BinaryHeap<Cand> = BinaryHeap::with_capacity(k + 1);
        for i in 0..self.len as u32 {
            let d = kern.l2(&q, self.vector(i));
            if heap.len() < k || d < heap.peek().unwrap().dist {
                heap.push(Cand { dist: d, id: i });
                if heap.len() > k {
                    heap.pop();
                }
            }
        }
        let mut v: Vec<Neighbor> = heap
            .into_sorted_vec()
            .into_iter()
            .map(|c| Neighbor {
                index: c.id,
                distance: c.dist,
            })
            .collect();
        if self.metric == Metric::Cosine {
            v.iter_mut().for_each(|e| e.distance *= 0.5);
        }
        v
    }

    #[doc(hidden)]
    pub fn code_step2(&self) -> f32 {
        self.q_step2
    }
    #[doc(hidden)]
    pub fn max_degree(&self) -> usize {
        self.max_degree0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize, dim: usize, seed: u64) -> Vec<f32> {
        let mut r = SplitMix(seed);
        (0..n * dim).map(|_| r.uniform() as f32).collect()
    }

    #[test]
    fn recall_is_high_on_random_data() {
        let (n, dim) = (5000, 32);
        let base = data(n, dim, 1);
        let queries = data(100, dim, 2);
        let idx = GraphIndex::build(
            &base,
            dim,
            Metric::L2,
            GraphConfig {
                threads: 4,
                ..Default::default()
            },
        );
        let mut hit = 0;
        for q in queries.chunks_exact(dim) {
            let truth: Vec<u32> = idx.exact(q, 10).iter().map(|x| x.index).collect();
            let got = idx.search(q, 10, 100);
            hit += got.iter().filter(|g| truth.contains(&g.index)).count();
            // exact distances returned
            let first = got[0];
            assert!((first.distance - l2_scalar(q, idx.vector(first.index))).abs() < 1e-3);
        }
        assert!(hit as f32 / 1000.0 > 0.95, "recall {}", hit as f32 / 1000.0);
    }

    #[test]
    fn cosine_matches_exact() {
        let (n, dim) = (2000, 16);
        let base = data(n, dim, 3);
        let idx = GraphIndex::build(&base, dim, Metric::Cosine, GraphConfig::default());
        let q = &data(1, dim, 4);
        let truth = idx.exact(q, 5);
        let got = idx.search(q, 5, 200);
        assert_eq!(truth[0].index, got[0].index);
        assert!(got[0].distance >= 0.0 && got[0].distance < 1.0);
    }

    #[test]
    fn empty_and_tiny() {
        let idx = GraphIndex::build(&[], 4, Metric::L2, GraphConfig::default());
        assert!(idx.search(&[0.0; 4], 3, 10).is_empty());
        let idx = GraphIndex::build(&[1.0, 0.0, 0.0, 0.0], 4, Metric::L2, GraphConfig::default());
        assert_eq!(idx.search(&[1.0, 0.0, 0.0, 0.0], 3, 10)[0].index, 0);
    }

    #[test]
    fn simd_matches_scalar() {
        let a = data(1, 133, 5);
        let b = data(1, 133, 6);
        let k = Kernels::detect();
        assert!((k.l2(&a, &b) - l2_scalar(&a, &b)).abs() < 1e-3);
        let ca: Vec<u8> = (0..96).map(|i| (i * 7 % 256) as u8).collect();
        let cb: Vec<u8> = (0..96).map(|i| (i * 13 % 256) as u8).collect();
        assert_eq!(k.sq_u8(&ca, &cb), sq_u8_scalar(&ca, &cb));
    }
}
