# Notes for agents

Read [docs/codebase-map.md](docs/codebase-map.md) first: it says where each piece lives, why it is built that way, and what each choice gained and cost.

## Build and check

Toolchain: Rust 1.98.0 (`rust-toolchain.toml`). These are the commands CI runs on every pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
QENLO_NO_AVX512=1 cargo test -p qenlo-core          # AVX2 kernels on an AVX-512 machine
RUSTFLAGS="--cfg qenlo_probe" cargo test -p qenlo-core  # real 1,024-row chunks
python -m unittest discover -s scripts -p "test_*.py"
python scripts/check_docs.py
```

Optional backends need extra flags: `--features gpu-wgpu` (GPU tests skip without a device unless `QENLO_REQUIRE_GPU=1`) and `--features usearch` (needs a C++ compiler). SDK tests need `target/release/libqenlo_ffi` built first; see each `sdk/*/README.md`. The full CI matrix is in [docs/ci.md](docs/ci.md).

## Rules that keep the repo honest

- Every search path must return the same top k as the FP64 reference (`CoreStore::search_reference`). Test new paths against it over the whole eligible set; filtering an unfiltered top k is not ground truth.
- Report what actually ran. `cpu_distance_path_for(rows, dimension)` names the CPU kernel; a cost that was not measured is `Measurement::Unavailable`, never zero.
- Storage fails closed. Never skip a corrupt file or fall back silently after a committed write.
- Every performance claim names its machine and links its raw data, and the docs list where Qenlo loses. Don't round a range into a single better number.
- After changing any doc, run `python scripts/build_llms_txt.py`. After adding or changing files under `research/`, `benchmarks/`, `docs/reports/` or `benchmark-results/`, run `python paper/scripts/inventory_evidence.py`. CI fails if either output is stale.
- Large archives under `research/` and `benchmark-results/` are evidence behind published numbers. Don't delete or rewrite them.

## Where to look

| Need | File |
| --- | --- |
| Public Rust API | `crates/qenlo/src/lib.rs` (`Collection`) |
| Exact CPU search and filters | `crates/qenlo-core/src/lib.rs`, `crates/qenlo-core/src/int8.rs` |
| On-disk format and recovery | `crates/qenlo/src/storage.rs`, [docs/qn-format-v1.md](docs/qn-format-v1.md), [docs/recovery-policy.md](docs/recovery-policy.md) |
| C ABI for SDKs | `crates/qenlo-ffi/src/lib.rs`, `crates/qenlo-ffi/qenlo.h` |
| Benchmarks and their limits | [docs/results-2026-12-12-exact-filtered.md](docs/results-2026-12-12-exact-filtered.md), [docs/highlights.md](docs/highlights.md) |
| Release steps | [RELEASING.md](RELEASING.md) |
| Product copy and UI rules | [PRODUCT.md](PRODUCT.md), [DESIGN.md](DESIGN.md) |
| Old working logs | [docs/history](docs/history) |
