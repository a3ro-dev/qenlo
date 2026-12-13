# Codebase map

A dense guide for people and agents who need to change Qenlo. It says where each piece lives, why it is built that way, and what each design choice gained and cost. Numbers come from the files linked next to them; where a number was measured on one machine, it says so.

## One search, end to end

1. An SDK call (Python, TypeScript, Go, Kotlin, Swift) crosses the C ABI in `crates/qenlo-ffi` as UTF-8 and plain buffers. Rust callers use `qenlo::Collection` directly.
2. `qenlo::Collection::search` (`crates/qenlo/src/lib.rs`) takes a read lock, picks a backend (CPU, WGPU or USearch HNSW), and times every phase into an `ExecutionReport`.
3. The CPU backend calls `qenlo_core::CoreStore`. `filter` turns the predicate (user id, timestamp range) into an ascending list of eligible row slots.
4. `scan_rows` scores only those slots. Above a row threshold it scores int8 codes first, keeps every row whose error bound could still reach the top k, and rescores those in FP64. Below it, it runs certified FP32 with FP64 rescoring. If neither SIMD screen exists it accumulates in FP64.
5. Large scans split into parts on a persistent std-only thread pool (`mod pool`). The parts' top-k lists merge by (distance, id).
6. The result says which kernel ran (`cpu_distance_path_for`), how many rows were eligible, and what each phase cost. Costs that were not measured are `Measurement::Unavailable`, never zero.

Writes go the other way: `Collection::commit` validates the batch against `CoreStore`, appends a WAL file and publishes it, then applies the batch in memory. Reopen loads the newest snapshot and replays the WALs after it.

## Crates

| Crate | Purpose | Key files |
| --- | --- | --- |
| `qenlo-core` | In-memory store, filters and exact CPU search. No I/O, no async. Builds for every target, including wasm32 and RISC-V. | `src/lib.rs` (store, filters, scan, pool, tests), `src/int8.rs` (int8 block kernels) |
| `qenlo` | The public `Collection`: durability, backend routing, GPU and HNSW paths, reports. | `src/lib.rs` (Collection, router, reports), `src/storage.rs` (snapshots, WAL, HEAD, MANIFEST, admission), `src/gpu.rs` + `src/gpu_exact.wgsl` (WGPU path), `src/usearch_backend.rs` (HNSW), `src/index_state.rs` (disposable index readiness file) |
| `qenlo-ffi` | Stable C ABI for the non-Rust SDKs. 31 exported functions; every one that can fail runs inside a `catch_unwind` helper (`ffi_status`, `ffi_pointer`, `json_pointer` and similar), so a Rust panic becomes an error, not an abort. Errors go to a thread-local `LAST_ERROR`, read with `qenlo_last_error`. | `src/lib.rs`, `qenlo.h` |
| `qenlo-mobile` | JNI and C bridge that runs the device-lab suite on Android and iOS and returns JSON. | `src/lib.rs` |
| `qenlo-browser` | Local inspector: axum web UI and a ratatui terminal UI over one collection. | `src/server.rs`, `src/state.rs`, `src/tui/*`, `src/web/*` |
| `qenlo-bench` | Benchmark CLI: datasets, replay, OTLP telemetry. | `src/main.rs`, `src/dataset.rs`, `src/replay.rs` |
| `qenlo-testkit` | Independent FP64 oracle for benchmarks. It never calls Qenlo's scoring or filtering. | `src/lib.rs`, `src/main.rs` |
| `qenlo-telemetry` | Device-lab collector and dashboard. Privacy-safe wire format shared by all testers. | `src/main.rs`, `dashboard.html` |

Feature flags on `qenlo`: default is the CPU path only. `gpu-wgpu` adds the WGPU path, `usearch` adds HNSW (needs a C++ compiler).

## qenlo-core in detail

**Data layout (`CoreStore`).** Rows live in 1,024-row `Chunk`s (8 rows under test, so every test crosses chunk edges; build with `--cfg qenlo_probe` to test the real size). Each chunk holds:
- `vectors`: normalized FP32 rows, padded to 8-float lanes.
- `codes`: int8 codes interleaved in 16-row blocks, four codes at a time, so one 64-byte load holds the same four dimensions of 16 rows and no horizontal sum is needed.
- `row_codes`: the same codes row by row, for sparse filters where whole blocks would waste reads.
- `scales`: per-row int8 scale, an upward-rounded L1 norm and the code sum.

Beside the chunks: `rows` (per-row metadata), `slot_timestamps` (one i64 per slot, so a broad range scan reads 8 bytes a row), `ids` (HashMap id to slot), `users` (BTreeMap user to slot set), and `timestamps` (one ordered set of (timestamp, slot)).

**Filters (`filter`).** A user filter walks that user's slot set and checks the timestamp column. A timestamp-only filter walks the ordered index, but once it has seen 1/32 of all rows (`RANGE_SCAN_PROBE_DIVISOR`) it switches to a sequential scan of `slot_timestamps`. The 1/32 was measured on one host; both paths are exact, so a wrong choice costs speed, never results.

**Kernel choice.** `cpu_distance_path_for(eligible_rows, dimension)` is the single source of truth, and search reports it.
- int8 screening runs when eligible rows reach `INT8_MIN_ROWS` (4,096, or 1,024 with AVX-512 VNNI) and the dimension is at most `INT8_MAX_DIMENSION` (65,536). The VNNI kernel biases the query by +128, so its worst-case sum is 255 × 127 × 65,536 ≈ 2.12e9, just under i32::MAX.
- Certified FP32 runs while `fp32_dot_error_bound(D)` exists (D × eps < 0.25, about D < 2^21).
- Otherwise FP64 reference kernels run.
- Kernels by ISA: AVX-512 VNNI, AVX2+FMA, NEON, portable. `QENLO_NO_AVX512=1` forces AVX2 for testing.

**Why the int8 screen is exact.** Each stored row is `x = scale × code + e` with `|e| ≤ scale/2`. From that and the L1 norms the scan computes an upper bound on each row's true similarity. A row is rescored in FP64 only if its bound can beat the current k-th best exact score, and that cutoff only rises. So the final top k equals the FP64 reference, including ties broken by id. The tests compare every path against `search_reference`.

**Threads.** `mod pool` keeps one worker per hardware thread. A query is split only when each part gets at least 2^18 row-dimensions (2^21 for int8), so small queries stay on one thread. A worker panic is caught and re-raised in the caller with its own message.

**Mutations.** `prepare(&self)` validates and quantizes a batch from a shared reference, so a caller can do it outside its write lock (in parallel above 4,096 adds); `apply_prepared` installs it. A `PreparedBatch` carries the store's identity and generation, so it cannot be applied to a different store or after another write.

## qenlo in detail

**Durability (`storage.rs`).** A collection is a directory:
- `canonical-<gen>.qdb` snapshots, `wal-<gen>.qwal` write-ahead files (generation zero-padded to 20 digits), a `HEAD` naming the current generation, and a `MANIFEST` with the dimension and the base and durable generations. `.qn` is the separate single-file export format (`export_qn`, `import_qn`).
- A commit stages `wal-*.pending`, fsyncs it, renames it into place, then writes HEAD. A failure before the rename is a plain error and removes the staged file. A failure after it is `CommitUncertain`, because the data may already be durable.
- Opening reads HEAD, loads the snapshot, replays WALs in order, verifies checksums, and deletes stale `.pending` files. Corruption fails closed; nothing is silently skipped.
- `MAX_LOAD_BYTES` (512 MiB by default, about 187k rows at 384 dimensions) caps what a collection may load. In-memory and on-disk adds both check it.
- Format: [qn-format-v1.md](qn-format-v1.md). Recovery rules: [recovery-policy.md](recovery-policy.md).

**Routing.** `BackendSelection` is `CpuExact`, `Automatic(mode)`, `WgpuRequired(mode)` or `Usearch`. Required backends return an error when they can't run; Automatic falls back to the CPU and reports that it did. Automatic keeps single queries on the CPU at any size, because a batch-1 GPU call lost to the int8 CPU scan at 100k eligible rows on all seven hosts measured ([gpu-crossover-int8](https://github.com/a3ro-dev/qenlo/blob/main/research/experiments/gpu-crossover-int8/results.md)). Batches of 8 or more, or a matching `RouterProfile`, go to the GPU.

**GPU (`gpu.rs`, `gpu_exact.wgsl`).** Vectors and metadata stay resident on the device under a hard byte budget (`DEFAULT_GPU_BUDGET_BYTES`, 512 MiB). Scoring is FP32 on the GPU with a different reduction order from the CPU, so scores are checked against the FP64 oracle within 1e-5 and two rows tied within 1e-5 may swap places. Top-k uses a tiled selector: each workgroup sorts 512 scores and keeps its k best, then one workgroup per query merges them. `k` is limited to `MAX_K` (64) on every backend. If the adapter or driver fails, Qenlo returns an error instead of reporting CPU time as GPU time. Design notes: [gpu-design.md](gpu-design.md).

**HNSW (`usearch_backend.rs`).** Optional approximate search. Recall depends on the data and filter and must be measured.

## SDKs

All five load the same `qenlo_ffi` library and wrap the C ABI. Each reads the native error before freeing a handle.

| SDK | Loader | Main file | Notes |
| --- | --- | --- | --- |
| Python | ctypes | `sdk/python/src/qenlo/_collection.py`, `_native.py` | `close()` waits for calls in flight. `torch.py` has `TorchIndex`, a derived, non-durable tensor snapshot. Published to PyPI. |
| TypeScript | koffi | `sdk/typescript/src/index.ts` | Node only. Published to npm. |
| Go | cgo, rpath to `sdk/go/native/<os>-<arch>` | `sdk/go/qenlo.go` | Native calls and their error reads run on one locked OS thread. Source build. |
| Kotlin/JVM | JNA, UTF-8 forced | `sdk/kotlin/src/main/kotlin/dev/qenlo/Qenlo.kt` | Source build. |
| Swift | SwiftPM, links `qenlo_ffi` | `sdk/apple/Sources/Qenlo/Qenlo.swift` | Source build; no binary target yet. |

## Apps

- `apps/android`: device-lab app (`MainActivity.java`, `NativeLab.java`) that calls `qenlo-mobile` over JNI.
- `apps/ios`: device-lab app (`QenloLabApp.swift`, `LabView.swift`), built with XcodeGen from `project.yml`.
- `apps/desktop`: Tauri app that starts the `qenlo-browser` engine on 127.0.0.1:3456 and shows its UI.

## Tests and checks

| Where | What it proves |
| --- | --- |
| `crates/qenlo-core/src/lib.rs` `mod tests` | Every scan path equals the FP64 reference, including near ties, chunk edges, deletes and every kernel. |
| `crates/qenlo/tests/recovery.rs` | Restart, corruption, interrupted publication, admission limits. |
| `crates/qenlo/tests/cpu_quality.rs` | HNSW recall and exact paths on fixtures (`--features usearch`). |
| `crates/qenlo-core/examples/scale_check.rs` | Large sizes against an independent FP64 brute force. Results in [benchmarks/scale-check](https://github.com/a3ro-dev/qenlo/blob/main/benchmarks/scale-check/README.md). |
| `crates/qenlo-core/examples/exact_bench.rs` | The December exact-filtered benchmark harness. |
| `sdk/*/tests` | Each SDK against the real native library. |
| `scripts/check_docs.py` | Versions and install lines in the docs match the packages. |
| `scripts/test_*.py` | The benchmark analysis scripts. |

CI is described in [ci.md](ci.md). The `research-evidence` job fails if `llms-full.txt` or `paper/audit/archive-inventory.json` is stale, so regenerate them when you change docs or evidence files.

## Where the evidence lives

| Path | Contents |
| --- | --- |
| `docs/results-2026-12-12-exact-filtered.md` | The December benchmark against eight systems: method, tables, limits. |
| `docs/highlights.md` | Headline numbers, including where Qenlo loses. |
| `docs/verification.md` | Commands, toolchains, hardware and outcomes of each verification run. |
| `benchmarks/` | Raw benchmark output by date and campaign. |
| `benchmark-results/` | Older retained RunPod runs and logs. |
| `research/` | Experiments, protocols, raw archives, notes. Large `.tar.gz` parts are evidence; do not delete them. |
| `paper/` | The benchmark paper (`paper/benchmark`), the archived kernel paper, audit files and their scripts. |
| [docs/history](https://github.com/a3ro-dev/qenlo/tree/main/docs/history) | Old working logs, kept for context. |

## Design choices: what they gained and what they cost

| Choice | Gain | Cost | Source |
| --- | --- | --- | --- |
| Exact search only by default | Results equal the FP64 reference; no recall to tune | Time grows with eligible rows; HNSW answers 100k × 384 in 1.5 ms against 12.9 ms exact | [highlights](highlights.md) |
| Filter first, then score only eligible rows | Narrow filters are cheap (1% eligible: 0.24 ms against Chroma's 43 ms on one laptop) | A broad filter costs as much as no filter | [highlights](highlights.md) |
| int8 screen with FP64 rescoring | Reads about a quarter of the bytes; single-thread 0.31 to 0.51× of certified FP32 at E=100k on six cloud CPUs | `add` about 16% slower (2.36 to 2.73 µs); about 2 bytes per dimension plus 20 B more per row in memory; loses below about 4,096 rows, so it is off there | [CHANGELOG](https://github.com/a3ro-dev/qenlo/blob/main/CHANGELOG.md) |
| Two int8 layouts (blocks and rows) | Dense and sparse filters both read only what they need | Doubles the int8 memory | `lib.rs` `Chunk` |
| 1,024-row chunks instead of one buffer | `add` no longer copies the store; build peak at 100k × 384 went 348 to 196 MiB | Scans cross chunk edges; tests use 8-row chunks to cover that | [CHANGELOG](https://github.com/a3ro-dev/qenlo/blob/main/CHANGELOG.md) |
| One ordered (timestamp, slot) set | Saves about 100 B per row against a set per timestamp | Range lookups sort slots afterwards | [CHANGELOG](https://github.com/a3ro-dev/qenlo/blob/main/CHANGELOG.md) |
| Range probe of 1/32 rows before a full timestamp scan | Broad ranges avoid slow index walks | The 1/32 was tuned on one host | `lib.rs` `filter` |
| Persistent std-only thread pool | No rayon dependency; at 100k rows on a 12-thread laptop, 15.2 to 6.6 ms | Small queries stay single-threaded by design | [CHANGELOG](https://github.com/a3ro-dev/qenlo/blob/main/CHANGELOG.md) |
| Single queries stay on the CPU in Automatic mode | The int8 CPU scan beat a batch-1 GPU call at 100k rows on all seven hosts | The GPU only helps batches of 8 or more | [gpu-crossover-int8](https://github.com/a3ro-dev/qenlo/blob/main/research/experiments/gpu-crossover-int8/results.md) |
| Tiled GPU top-k selector | 1.86 to 0.41 ms at 30k eligible rows, k=64 | More shader code; a faster "lane-minimum" candidate won 5 and lost 7 of 12 paired cells and was rejected | [CHANGELOG](https://github.com/a3ro-dev/qenlo/blob/main/CHANGELOG.md), [implementation status](implementation-status.md) |
| WAL plus snapshots, fail closed | Committed writes survive crashes; corruption is reported, not hidden | No WAL compaction yet; deleted vectors stay in snapshots until rewritten | [recovery-policy](recovery-policy.md) |
| One C ABI for every SDK | One native library to build and test | Each SDK must copy the error before freeing; ABI error codes are not versioned yet | `qenlo-ffi` |

## Open decisions before 1.0

These are design questions, not bugs. Each needs a choice from the maintainer.

- WAL compaction, and whether snapshots should keep deleted vectors.
- Versioned ABI error codes.
- How the Go module ships its native libraries; a Swift binary target and running `swift test` in CI.
- Whether 512 MiB is the right default for `MAX_LOAD_BYTES`.
- The `MAX_K` limit of 64, the GPU device budget, and GPU async behaviour.
- `export_qn` uses hard links, which FAT file systems do not support.
- CPU `prepare` fsyncs while holding the write lock.
- The crates and the Python and TypeScript packages are at 0.1.0-beta.2, but the desktop app and Android app manifests say 0.1.0; bump all of them together at release.
