# Scale check: exactness at up to 4M rows, against an independent brute force

`crates/qenlo-core/examples/scale_check.rs` builds a corpus, ingests it into `CoreStore`,
and checks every result of `search` and `search_batch` against a top-10 brute force written
in the example itself (FP64 cosine over the raw input vectors; it shares no code with
qenlo-core). A result passes when every hit satisfies the filter, no id repeats, the count is
min(10, eligible), each distance matches the true distance at that rank within 1e-5, and each
returned row's true distance is within 1e-6 of the 10th true distance (tie order may differ).
The example exits non-zero on any mismatch.

```sh
cargo run -p qenlo-core --release --example scale_check -- 1000000 384 32
# real vectors (little-endian f32, row-major):
cargo run -p qenlo-core --release --example scale_check -- 1000000 960 64 train.f32 test.f32
```

Synthetic corpus: 256 cluster centres plus noise, every 100th row an exact copy of an earlier
row (so ties occur), 1,000 users, timestamp = row index. Queries are corpus rows plus small
noise. Four filters per run: none, a 10% time range, one user (0.1%), and one user inside the
time range (0.01%).

## Results, 2026-12-13

Host: 4 vCPU Intel Xeon 2.1 GHz (AVX-512 VNNI), 15 GB RAM, Linux, rustc 1.98.0, release
build. Raw lines: [2026-12-13-xeon-4vcpu.jsonl](2026-12-13-xeon-4vcpu.jsonl).

Every one of the 48 runs passed: 1,600 single-query results and 1,600 batch results, all
exact.

| Rows × dimension | Kernel (no filter) | No filter p50 | Batch QPS (no filter) | 10% time range p50 | Peak RSS |
|---|---|---|---|---|---|
| 1M × 96 | int8 AVX-512 VNNI | 3.1 ms | 1,577 | 1.5 ms | 1.1 GiB |
| 4M × 96 | int8 AVX-512 VNNI | 17.7 ms | 332 | 11.6 ms | 4.2 GiB |
| 1M × 384 | int8 AVX-512 VNNI | 10.3 ms | 525 | 1.7 ms | 3.8 GiB |
| 2M × 384 | int8 AVX-512 VNNI | 20.1 ms | 255 | 4.4 ms | 7.5 GiB |
| 500k × 768 | int8 AVX-512 VNNI | 8.0 ms | 508 | 1.3 ms | – |
| 200k × 1,536 | int8 AVX-512 VNNI | 6.0 ms | 582 | 1.1 ms | – |
| 20k × 4,096 | int8 AVX-512 VNNI | 2.2 ms | 1,106 | 0.65 ms | – |
| 2k × 70,000 | FP32 AVX2+FMA (above the int8 limit) | 19.9 ms | 54 | 1.7 ms | – |
| 40 × 2,200,000 | FP64 AVX2+FMA (beyond the FP32 error bound) | 62.5 ms | 41 | 13.2 ms | 2.4 GiB |
| GIST 1M × 960 (real data) | int8 AVX-512 VNNI | 22.3 ms | 229 | 3.4 ms | 9.2 GiB |
| 1M × 384, `QENLO_NO_AVX512=1` | int8 AVX2 | 10.2 ms | 287 | 2.1 ms | – |
| 200k × 384, aarch64 under qemu | int8 NEON | passed (speed not meaningful) | | | |

How to read it:

- p50 is single-query latency with Qenlo's default route, which may split one scan over all
  four cores. Batch QPS is one `search_batch` call with all queries.
- Peak RSS includes the example's own copy of the raw vectors and FP64 norms (about
  4 × D + 8 bytes per row), so the store itself uses less. For GIST that copy is 3.9 GB of the
  9.2 GiB.
- GIST has 10 all-zero rows. Cosine distance is undefined for them and Qenlo rejects them, so
  they are left out of both the store and the truth.
- Only x86-64 speed is measured. The aarch64 run checks that the NEON kernels return exact
  results at 200k rows; qemu-user timing says nothing about ARM hardware.
