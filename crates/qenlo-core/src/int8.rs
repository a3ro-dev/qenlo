//! Exact int8 dot kernels for the certified first pass, one per instruction set.
//!
//! Codes are stored in blocks of [`BLOCK_ROWS`] rows, interleaved four codes at a time: for code
//! group `g` (codes `4g..4g+4`) the block holds row 0's four codes, then row 1's, ... then row 15's.
//! One 64-byte load therefore holds the same four dimensions of all 16 rows, so a kernel multiplies
//! it by the query's four codes broadcast to every lane and accumulates one row per lane. No
//! horizontal reduction is ever needed, which is what made a row-at-a-time scan slow at small
//! dimensions.
//!
//! Every kernel returns the exact integer dots, so the certified bound in `lib.rs` holds whichever
//! one runs. The AVX-512 VNNI kernel multiplies unsigned by signed bytes (`vpdpbusd`), so it takes
//! the query biased by +128 and subtracts `128 * sum(row)` afterwards.

/// Rows per interleaved code block.
pub(crate) const BLOCK_ROWS: usize = 16;

/// The query's codes in both forms a kernel may want, zero-padded to the code stride.
pub(crate) struct QueryCodes {
    pub(crate) signed: Vec<i8>,
    /// Read only by the x86-64 AVX-512 VNNI kernel (`vpdpbusd` takes unsigned bytes).
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    pub(crate) biased: Vec<u8>,
}

impl QueryCodes {
    pub(crate) fn new(signed: Vec<i8>) -> Self {
        let biased = signed
            .iter()
            .map(|&code| (code as i16 + 128) as u8)
            .collect();
        Self { signed, biased }
    }
}

/// `(query, one interleaved block of BLOCK_ROWS * stride codes, row code sums) -> 16 exact dots`.
pub(crate) type BlockKernel = fn(&QueryCodes, &[i8], &[i32; BLOCK_ROWS]) -> [i32; BLOCK_ROWS];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Isa {
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    Avx512Vnni,
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    Avx2,
    #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
    Neon,
    Portable,
}

pub(crate) fn select() -> (Isa, BlockKernel) {
    static KERNEL: std::sync::OnceLock<(Isa, BlockKernel)> = std::sync::OnceLock::new();
    *KERNEL.get_or_init(detect)
}

fn detect() -> (Isa, BlockKernel) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::env::var_os("QENLO_NO_AVX512").is_none()
            && std::is_x86_feature_detected!("avx512f")
            && std::is_x86_feature_detected!("avx512bw")
            && std::is_x86_feature_detected!("avx512vnni")
        {
            // SAFETY: selected only after runtime detection of every feature the kernel enables.
            return (Isa::Avx512Vnni, |q, block, sums| unsafe {
                block_avx512_vnni(&q.biased, block, sums)
            });
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: selected only after runtime AVX2 detection.
        return (Isa::Avx2, |q, block, _| unsafe {
            block_avx2(&q.signed, block)
        });
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is part of the AArch64 baseline.
        return (Isa::Neon, |q, block, _| unsafe {
            block_neon(&q.signed, block)
        });
    }
    #[allow(unreachable_code)]
    (Isa::Portable, |q, block, _| {
        block_portable(&q.signed, block)
    })
}

/// Write one row's codes (row-major, `stride` long) into its lane of an interleaved block.
pub(crate) fn scatter_row(block: &mut [i8], lane: usize, row: &[i8]) {
    for (group, codes) in row.as_chunks::<4>().0.iter().enumerate() {
        let at = (group * BLOCK_ROWS + lane) * 4;
        block[at..at + 4].copy_from_slice(codes);
    }
}

pub(crate) fn block_portable(query: &[i8], block: &[i8]) -> [i32; BLOCK_ROWS] {
    let mut out = [0i32; BLOCK_ROWS];
    for (codes, lanes) in query
        .as_chunks::<4>()
        .0
        .iter()
        .zip(block.as_chunks::<{ 4 * BLOCK_ROWS }>().0)
    {
        for (lane, row) in lanes.as_chunks::<4>().0.iter().enumerate() {
            out[lane] += codes
                .iter()
                .zip(row)
                .map(|(&a, &b)| i32::from(a) * i32::from(b))
                .sum::<i32>();
        }
    }
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
unsafe fn block_avx512_vnni(
    biased: &[u8],
    block: &[i8],
    sums: &[i32; BLOCK_ROWS],
) -> [i32; BLOCK_ROWS] {
    use std::arch::x86_64::*;
    let groups = biased.len() / 4;
    debug_assert_eq!(block.len(), groups * 64);
    let mut acc0 = _mm512_setzero_si512();
    let mut acc1 = _mm512_setzero_si512();
    let (q, b) = (biased.as_ptr(), block.as_ptr());
    let mut group = 0;
    // SAFETY: group < groups, so each 4-byte query read and 64-byte block read is in bounds.
    unsafe {
        while group + 2 <= groups {
            let q0 = _mm512_set1_epi32(q.add(group * 4).cast::<i32>().read_unaligned());
            let q1 = _mm512_set1_epi32(q.add(group * 4 + 4).cast::<i32>().read_unaligned());
            acc0 = _mm512_dpbusd_epi32(acc0, q0, _mm512_loadu_si512(b.add(group * 64).cast()));
            acc1 = _mm512_dpbusd_epi32(acc1, q1, _mm512_loadu_si512(b.add(group * 64 + 64).cast()));
            group += 2;
        }
        if group < groups {
            let q0 = _mm512_set1_epi32(q.add(group * 4).cast::<i32>().read_unaligned());
            acc0 = _mm512_dpbusd_epi32(acc0, q0, _mm512_loadu_si512(b.add(group * 64).cast()));
        }
        let bias = _mm512_slli_epi32::<7>(_mm512_loadu_si512(sums.as_ptr().cast()));
        let mut out = [0i32; BLOCK_ROWS];
        _mm512_storeu_si512(
            out.as_mut_ptr().cast(),
            _mm512_sub_epi32(_mm512_add_epi32(acc0, acc1), bias),
        );
        out
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn block_avx2(query: &[i8], block: &[i8]) -> [i32; BLOCK_ROWS] {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    let groups = query.len() / 4;
    debug_assert_eq!(block.len(), groups * 64);
    // acc[k] holds rows 4k..4k+4 as pairs: [r0 lo, r0 hi, r1 lo, r1 hi, ...].
    let mut acc = [_mm256_setzero_si256(); 4];
    let (q, b) = (query.as_ptr(), block.as_ptr());
    // SAFETY: group < groups, so each 4-byte query read and 64-byte block read is in bounds.
    unsafe {
        for group in 0..groups {
            let codes = q.add(group * 4).cast::<i32>().read_unaligned();
            let wide = _mm256_cvtepi8_epi16(_mm_set1_epi32(codes));
            for (k, sum) in acc.iter_mut().enumerate() {
                let rows = _mm_loadu_si128(b.add(group * 64 + k * 16).cast());
                *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(_mm256_cvtepi8_epi16(rows), wide));
            }
        }
    }
    let mut pairs = [0i32; 32];
    for (k, sum) in acc.iter().enumerate() {
        // SAFETY: each store writes eight i32 values inside `pairs`.
        unsafe { _mm256_storeu_si256(pairs.as_mut_ptr().add(k * 8).cast(), *sum) };
    }
    std::array::from_fn(|lane| pairs[lane * 2] + pairs[lane * 2 + 1])
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn block_neon(query: &[i8], block: &[i8]) -> [i32; BLOCK_ROWS] {
    use std::arch::aarch64::*;
    let groups = query.len() / 4;
    debug_assert_eq!(block.len(), groups * 64);
    // acc[k] holds rows 2k, 2k+1 as pairs: [r0 lo, r0 hi, r1 lo, r1 hi].
    // SAFETY: group < groups, so each 4-byte query read and 16-byte block read is in bounds.
    unsafe {
        let mut acc = [vdupq_n_s32(0); 8];
        for group in 0..groups {
            let codes = vreinterpret_s8_s32(vdup_n_s32(
                query.as_ptr().add(group * 4).cast::<i32>().read_unaligned(),
            ));
            for k in 0..4 {
                let rows = vld1q_s8(block.as_ptr().add(group * 64 + k * 16));
                // 127 * 127 * 2 fits an i16, so the pairwise widening adds are exact.
                acc[2 * k] = vpadalq_s16(acc[2 * k], vmull_s8(vget_low_s8(rows), codes));
                acc[2 * k + 1] = vpadalq_s16(acc[2 * k + 1], vmull_s8(vget_high_s8(rows), codes));
            }
        }
        let mut pairs = [0i32; 32];
        for (k, sum) in acc.iter().enumerate() {
            vst1q_s32(pairs.as_mut_ptr().add(k * 4), *sum);
        }
        std::array::from_fn(|lane| pairs[lane * 2] + pairs[lane * 2 + 1])
    }
}

/// `(query, one row-major row of stride codes, the row's code sum) -> exact dot`. Used when the
/// eligible rows are too sparse for whole blocks to pay.
pub(crate) type RowKernel = fn(&QueryCodes, &[i8], i32) -> i32;

pub(crate) fn select_row() -> RowKernel {
    static KERNEL: std::sync::OnceLock<RowKernel> = std::sync::OnceLock::new();
    *KERNEL.get_or_init(detect_row)
}

fn detect_row() -> RowKernel {
    #[cfg(target_arch = "x86_64")]
    {
        if select().0 == Isa::Avx512Vnni && std::is_x86_feature_detected!("avx512vl") {
            // SAFETY: `select` chose VNNI only after detecting AVX-512F/BW/VNNI, and VL is
            // checked here. The row kernel uses 256-bit registers: a sparse scan runs it on rows
            // scattered in memory, where 512-bit instructions' clock penalty costs more than
            // their width saves.
            return |q, row, sum| unsafe { row_avx512_vnni(&q.biased, row, sum) };
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: selected only after runtime AVX2 detection.
        return |q, row, _| unsafe { row_avx2(&q.signed, row) };
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is part of the AArch64 baseline.
        return |q, row, _| unsafe { row_neon(&q.signed, row) };
    }
    #[allow(unreachable_code)]
    |q, row, _| row_portable(&q.signed, row)
}

pub(crate) fn row_portable(query: &[i8], row: &[i8]) -> i32 {
    query
        .iter()
        .zip(row)
        .map(|(&a, &b)| i32::from(a) * i32::from(b))
        .sum()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn row_avx512_vnni(biased: &[u8], row: &[i8], sum: i32) -> i32 {
    use std::arch::x86_64::*;
    let n = row.len().min(biased.len());
    let (q, r) = (biased.as_ptr(), row.as_ptr());
    let mut acc0 = _mm256_setzero_si256();
    let mut acc1 = _mm256_setzero_si256();
    let mut at = 0;
    // SAFETY: full loads stay below n; the tail load is masked to the n - at remaining bytes.
    unsafe {
        while at + 64 <= n {
            acc0 = _mm256_dpbusd_epi32(
                acc0,
                _mm256_loadu_si256(q.add(at).cast()),
                _mm256_loadu_si256(r.add(at).cast()),
            );
            acc1 = _mm256_dpbusd_epi32(
                acc1,
                _mm256_loadu_si256(q.add(at + 32).cast()),
                _mm256_loadu_si256(r.add(at + 32).cast()),
            );
            at += 64;
        }
        while at < n {
            let left = (n - at).min(32);
            let mask: __mmask32 = if left == 32 {
                u32::MAX
            } else {
                (1u32 << left) - 1
            };
            acc0 = _mm256_dpbusd_epi32(
                acc0,
                _mm256_maskz_loadu_epi8(mask, q.add(at).cast()),
                _mm256_maskz_loadu_epi8(mask, r.add(at).cast()),
            );
            at += left;
        }
        let acc = _mm256_add_epi32(acc0, acc1);
        let half = _mm_add_epi32(
            _mm256_castsi256_si128(acc),
            _mm256_extracti128_si256::<1>(acc),
        );
        let pairs = _mm_add_epi32(half, _mm_shuffle_epi32::<0b01_00_11_10>(half));
        let total = _mm_add_epi32(pairs, _mm_shuffle_epi32::<0b10_11_00_01>(pairs));
        _mm_cvtsi128_si32(total) - (sum << 7)
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn row_avx2(query: &[i8], row: &[i8]) -> i32 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    let n = row.len().min(query.len());
    let (q, r) = (query.as_ptr(), row.as_ptr());
    let mut acc = _mm256_setzero_si256();
    let mut at = 0;
    // SAFETY: each 16-byte load starts at most n - 16 bytes in.
    unsafe {
        while at + 16 <= n {
            let a = _mm256_cvtepi8_epi16(_mm_loadu_si128(q.add(at).cast()));
            let b = _mm256_cvtepi8_epi16(_mm_loadu_si128(r.add(at).cast()));
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(a, b));
            at += 16;
        }
    }
    let mut lanes = [0i32; 8];
    // SAFETY: lanes holds exactly one 256-bit vector.
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), acc) };
    lanes.iter().sum::<i32>() + row_portable(&query[at..n], &row[at..n])
}

#[cfg(target_arch = "aarch64")]
unsafe fn row_neon(query: &[i8], row: &[i8]) -> i32 {
    use std::arch::aarch64::*;
    let n = row.len().min(query.len());
    let mut at = 0;
    // SAFETY: each 8-byte load starts at most n - 8 bytes in.
    unsafe {
        let mut acc = vdupq_n_s32(0);
        while at + 8 <= n {
            let product = vmull_s8(
                vld1_s8(query.as_ptr().add(at)),
                vld1_s8(row.as_ptr().add(at)),
            );
            acc = vpadalq_s16(acc, product);
            at += 8;
        }
        vaddvq_s32(acc) + row_portable(&query[at..n], &row[at..n])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row kernel this CPU can run, plus the dispatcher's pick, so a kernel the selector
    /// passes over on this host (AVX2 under VNNI) is still checked.
    fn row_kernels() -> Vec<(&'static str, RowKernel)> {
        let mut out: Vec<(&'static str, RowKernel)> =
            vec![("portable", |q, row, _| row_portable(&q.signed, row))];
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx512f")
            && std::is_x86_feature_detected!("avx512bw")
            && std::is_x86_feature_detected!("avx512vl")
            && std::is_x86_feature_detected!("avx512vnni")
        {
            // SAFETY: every feature the kernel enables was detected above.
            out.push(("avx512-vnni", |q, row, sum| unsafe {
                row_avx512_vnni(&q.biased, row, sum)
            }));
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 was detected above.
            out.push(("avx2", |q, row, _| unsafe { row_avx2(&q.signed, row) }));
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: NEON is part of the AArch64 baseline.
        out.push(("neon", |q, row, _| unsafe { row_neon(&q.signed, row) }));
        out.push(("selected", select_row()));
        out
    }

    /// Every block kernel this CPU can run, plus the dispatcher's pick.
    fn block_kernels() -> Vec<(&'static str, BlockKernel)> {
        let mut out: Vec<(&'static str, BlockKernel)> =
            vec![("portable", |q, block, _| block_portable(&q.signed, block))];
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx512f")
            && std::is_x86_feature_detected!("avx512bw")
            && std::is_x86_feature_detected!("avx512vnni")
        {
            // SAFETY: every feature the kernel enables was detected above.
            out.push(("avx512-vnni", |q, block, sums| unsafe {
                block_avx512_vnni(&q.biased, block, sums)
            }));
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 was detected above.
            out.push(("avx2", |q, block, _| unsafe {
                block_avx2(&q.signed, block)
            }));
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: NEON is part of the AArch64 baseline.
        out.push(("neon", |q, block, _| unsafe {
            block_neon(&q.signed, block)
        }));
        out.push(("selected", select().1));
        out
    }

    #[test]
    fn every_row_kernel_matches_the_portable_dot() {
        for (name, kernel) in row_kernels() {
            check_row_kernel(name, kernel);
        }
    }

    fn check_row_kernel(name: &str, kernel: RowKernel) {
        for stride in [16usize, 20, 48, 64, 100, 112, 128, 256, 784, 960] {
            let mut state = 7u32 + stride as u32;
            let mut next = || {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8 as i8
            };
            let query: Vec<i8> = (0..stride).map(|_| next()).collect();
            let row: Vec<i8> = (0..stride).map(|_| next()).collect();
            let sum = row.iter().map(|&code| i32::from(code)).sum();
            let codes = QueryCodes::new(query.clone());
            assert_eq!(
                kernel(&codes, &row, sum),
                row_portable(&query, &row),
                "{name} stride {stride}"
            );
        }
    }

    #[test]
    fn every_kernel_matches_the_row_dot() {
        for (name, kernel) in block_kernels() {
            check_block_kernel(name, kernel);
        }
    }

    fn check_block_kernel(name: &str, kernel: BlockKernel) {
        for stride in [16usize, 48, 64, 112, 128, 256, 784, 960] {
            for seed in 0..3u32 {
                let make = |i: usize, salt: u32| {
                    let x = (i as u32)
                        .wrapping_mul(2_654_435_761)
                        .wrapping_add(seed * 97 + salt);
                    (((x >> 7) % 255) as i32 - 127) as i8
                };
                let query: Vec<i8> = (0..stride).map(|i| make(i, 1)).collect();
                let rows: Vec<Vec<i8>> = (0..BLOCK_ROWS)
                    .map(|lane| (0..stride).map(|i| make(i, 10 + lane as u32)).collect())
                    .collect();
                let mut block = vec![0i8; stride * BLOCK_ROWS];
                let mut sums = [0i32; BLOCK_ROWS];
                for (lane, row) in rows.iter().enumerate() {
                    scatter_row(&mut block, lane, row);
                    sums[lane] = row.iter().map(|&c| i32::from(c)).sum();
                }
                let got = kernel(&QueryCodes::new(query.clone()), &block, &sums);
                assert_eq!(
                    got,
                    block_portable(&query, &block),
                    "{name} stride {stride}"
                );
                for (lane, row) in rows.iter().enumerate() {
                    let want: i32 = query
                        .iter()
                        .zip(row)
                        .map(|(&a, &b)| i32::from(a) * i32::from(b))
                        .sum();
                    assert_eq!(got[lane], want, "{name} stride {stride} lane {lane}");
                }
            }
        }
    }
}
