# Exact filtered search benchmark, 11–12 Dec 2026

Everything here was measured on one machine: a 4 vCPU Intel Xeon at 2.1 GHz with AVX-512 VNNI, 15 GB RAM, no GPU, Linux. The 4 vCPUs are most likely 2 cores with 2 hyperthreads each, and run-to-run noise on this machine is up to about ±30%, so every Qenlo row is a range over at least two runs. 

## exact (brute-force) filtered vector search, in process

**Claim:** on this machine, Qenlo is the fastest of the systems tested at exact top-10 cosine search, with and without metadata filters, in all 36 setups (2 datasets × 6 filters × 3 modes), at recall 1.0. Every result matches the FP64 reference distance for distance.

![Qenlo's lead over the fastest other system in each of the 36 setups](img/exact-filtered-speedup.png)

![Queries per second for single queries on all cores, Qenlo against the fastest other system](img/exact-filtered-qps.png)

`benchmarks/exact-filtered/charts.py` draws the charts from the paper's `paper/benchmark/build/data.json`, which holds the unrounded numbers behind the tables below (the file is not committed; `python paper/benchmark/data.py` rebuilds it from `benchmarks/exact-filtered/results.jsonl`), using the slowest Qenlo run in each cell.

Queries per second, higher is better. Qenlo shows the range over two runs of the final code (r7). Other systems were measured once each: usearch on GloVe in r5, everything else in r4, and the one cell run in both uses the faster. In the all-cores column a system's one-core result also counts, marked "(1 core)", because an engine is free to use fewer cores than it is given. Qenlo's final numbers come from a later session with newer code than the other systems' runs. Against the same rival numbers, Qenlo's r6 code was also first in all 36 setups, its r4 code (the session the other systems ran in) lost 3, two of them by under 1%, and its r5 code lost 2, all in batched throughput on NYTimes with one user. Throughput for Qenlo uses its batch API.

#### NYTimes, 290k × 256

| filter | eligible | mode | Qenlo (Rust API) | Qenlo (Python SDK) | best other | runner-up |
|---|---|---|---|---|---|---|
| none | 289761 | single, 1 thread | 274–295 | – | numpy-1thread 46 | faiss-flat 38 |
| none | 289761 | single, all cores | 647–654 | 555–598 | qdrant-grpc 49 | numpy-1thread (1 core) 46 |
| none | 289761 | throughput, 4 threads | 3,860–4,095 | – | faiss-flat 766 | qdrant-grpc 327 |
| ts50 | 144880 | single, 1 thread | 312–318 | – | faiss-flat 58 | qdrant-edge 34 |
| ts50 | 144880 | single, all cores | 741–762 | 684–714 | qdrant-grpc 62 | faiss-flat (1 core) 58 |
| ts50 | 144880 | throughput, 4 threads | 3,804–3,954 | – | qdrant-grpc 491 | faiss-flat 289 |
| ts10 | 28976 | single, 1 thread | 818–877 | – | faiss-flat 277 | qdrant-edge 258 |
| ts10 | 28976 | single, all cores | 1,131–1,218 | 1,061–1,075 | faiss-flat (1 core) 277 | qdrant-edge (1 core) 258 |
| ts10 | 28976 | throughput, 4 threads | 10,800–11,279 | – | qdrant-grpc 1,534 | faiss-flat 1,146 |
| ts1 | 2897 | single, 1 thread | 8,450–8,692 | – | qdrant-edge 2,010 | usearch-exact 1,653 |
| ts1 | 2897 | single, all cores | 8,742–8,826 | 5,193–5,459 | qdrant-edge (1 core) 2,010 | usearch-exact (1 core) 1,653 |
| ts1 | 2897 | throughput, 4 threads | 54,148–61,022 | – | usearch-exact 12,962 | qdrant-edge 7,677 |
| user0.1 | 290 | single, 1 thread | 76,403–79,497 | – | qdrant-edge 20,988 | usearch-exact 16,881 |
| user0.1 | 290 | single, all cores | 82,086–83,974 | 30,865–31,392 | qdrant-edge (1 core) 20,988 | usearch-exact (1 core) 16,881 |
| user0.1 | 290 | throughput, 4 threads | 313,898–327,243 | – | usearch-exact 114,634 | qdrant-edge 32,863 |
| user+ts50 | 152 | single, 1 thread | 118,340–134,273 | – | usearch-exact 27,880 | qdrant-edge 25,560 |
| user+ts50 | 152 | single, all cores | 132,753–151,560 | 37,612–38,829 | usearch-exact (1 core) 27,880 | qdrant-edge (1 core) 25,560 |
| user+ts50 | 152 | throughput, 4 threads | 402,840–438,614 | – | usearch-exact 206,867 | qdrant-edge 35,835 |

#### GloVe, 1.18M × 100

| filter | eligible | mode | Qenlo (Rust API) | Qenlo (Python SDK) | best other | runner-up |
|---|---|---|---|---|---|---|
| none | 1183514 | single, 1 thread | 49–55 | – | numpy-1thread 20 | faiss-flat 17 |
| none | 1183514 | single, all cores | 190–191 | 190–191 | qdrant-grpc 24 | numpy-1thread (1 core) 20 |
| none | 1183514 | throughput, 4 threads | 1,864–1,921 | – | faiss-flat 453 | qdrant-grpc 124 |
| ts50 | 591757 | single, 1 thread | 80–92 | – | faiss-flat 21 | usearch-exact 12 |
| ts50 | 591757 | single, all cores | 250–255 | 256–256 | faiss-flat (1 core) 21 | qdrant-grpc 17 |
| ts50 | 591757 | throughput, 4 threads | 1,753–1,906 | – | qdrant-grpc 178 | usearch-exact 88 |
| ts10 | 118351 | single, 1 thread | 213–216 | – | usearch-exact 63 | qdrant-edge 49 |
| ts10 | 118351 | single, all cores | 348–355 | 352–367 | qdrant-grpc 77 | usearch-exact (1 core) 63 |
| ts10 | 118351 | throughput, 4 threads | 3,572–3,973 | – | qdrant-grpc 745 | usearch-exact 417 |
| ts1 | 11835 | single, 1 thread | 1,624–1,700 | – | qdrant-edge 714 | numpy-1thread 695 |
| ts1 | 11835 | single, all cores | 1,737–1,772 | 1,407–1,599 | qdrant-edge (1 core) 714 | numpy-1thread (1 core) 695 |
| ts1 | 11835 | throughput, 4 threads | 28,291–31,776 | – | usearch-exact 6,239 | qdrant-grpc 2,743 |
| user0.1 | 1184 | single, 1 thread | 26,182–27,850 | – | usearch-exact 5,615 | qdrant-edge 4,457 |
| user0.1 | 1184 | single, all cores | 26,253–28,159 | 18,999–19,771 | usearch-exact (1 core) 5,615 | qdrant-edge (1 core) 4,457 |
| user0.1 | 1184 | throughput, 4 threads | 116,342–128,547 | – | usearch-exact 40,321 | qdrant-edge 14,113 |
| user+ts50 | 597 | single, 1 thread | 43,306–43,816 | – | usearch-exact 10,608 | qdrant-edge 7,516 |
| user+ts50 | 597 | single, all cores | 51,676–54,424 | 28,528–28,639 | usearch-exact (1 core) 10,608 | qdrant-edge (1 core) 7,516 |
| user+ts50 | 597 | throughput, 4 threads | 321,258–341,217 | – | usearch-exact 77,848 | qdrant-edge 20,146 |

### How it was measured

- **Datasets:** NYTimes (290k × 256) and GloVe (1.18M × 100) from ann-benchmarks, cosine, 1,000 queries (100 for LanceDB, DuckDB and sqlite-vec, which are slow). Each row gets a synthetic `user` id (1,000 users) and a timestamp, so every system filters the same rows.
- **Filters:** none; timestamp range keeping 50%, 10%, 1% of rows; one user (0.1%); one user and 50% of their timestamps.
- **Modes:** *single, 1 thread*: one query at a time on one core. *single, all cores*: one query at a time, the engine may use every core. *throughput*: as many queries per second as the system can do on 4 cores, with whatever batching it offers.
- **Recall** is tie-aware: a hit counts if its true FP64 distance is no larger than the true 10th distance. NYTimes has duplicate vectors, so plain id recall would penalise valid orders. Recall is scored after the clock stops for every system.
- **Other systems and settings** (each at its best exact setting I could find):
  - FAISS 1.16.1 `IndexFlatIP`, vectors pre-normalized outside the ingest timing, filters as a bitmap `IDSelector` built outside the query timing (both favour FAISS).
  - usearch 2.26.6 exact search. Its exact path takes no filter, so for filtered cases the eligible rows are copied out first, outside the timing (favours usearch).
  - Qdrant 1.20.3, built from source, over **gRPC** (`prefer_grpc=True`, port 6334): plain storage with `exact=True`, integer payload indexes on both filter fields, indexing off, `with_payload=False`; throughput uses batches of 64.
  - Qdrant Edge (qdrant-edge-py 0.9.0), Qdrant's in-process engine, tuned per Qdrant's docs: payload in RAM, integer payload indexes, HNSW off, optimized into 4 segments, nothing returned but ids and scores.
  - LanceDB 0.42.1 brute force with prefilter, default threads (no index, so recall 1.0; IVF-PQ is approximate and out of scope here).
  - DuckDB 2.0.1 SQL brute force on one thread (`SET threads=1`); sqlite-vec 0.1.9 `vec0` with metadata columns; NumPy 2.5.5 matvec on one thread.
- **Qenlo** rows come from two front ends: the Rust API (`crates/qenlo-core/examples/exact_bench.rs`) and the Python SDK (`Collection.search`, one call per query). The other systems were driven from Python, so the Rust rows skip a Python call per query that the other rows pay. The Python SDK column is the like-for-like comparison. Both Qenlo front ends run 20 untimed warm-up queries before each setup; the other systems run none.

### How Qenlo gets there

Each row is stored as padded FP32 and as int8 codes with a per-row scale. A query first scans int8 codes with VNNI (AVX-512), AVX2, NEON or portable kernels, keeps every row whose certified upper bound can still reach the top k, and rescores those in FP64. Single queries read row-major codes with prefetch; dense batches read 16-row interleaved blocks behind a branch-free FP32 screen. Filters use a user index, a timestamp index, and a timestamp column for broad ranges. Batch ingest normalizes and quantizes in parallel and builds the id and timestamp indexes in bulk.

### Where Qenlo is not ahead, or costs more

- **Ingest:** Qenlo loads NYTimes in 0.6 s and GloVe in 1.5–1.6 s (Rust batch API; 1.0 s and 2.5 s through the Python SDK). FAISS takes 0.15 s and 0.25 s, but it only copies pre-normalized vectors and keeps no metadata. DuckDB loads GloVe in 1.0 s. Qenlo loads faster than sqlite-vec (2.7 s / 8.8 s), Qdrant Edge (7.9 s / 33.7 s) and Qdrant over gRPC (12.6 s / 44.2 s). It loads faster than LanceDB on NYTimes (1.1 s), and on GloVe the two are about even (LanceDB 1.6 s). So Qenlo is not the fastest at ingest.
![Ingest time for each system on both datasets](img/exact-filtered-ingest.png)

- **Memory** (worked out from the storage layout, not measured): int8 codes are stored twice (row-major for single queries, interleaved for batches), which costs `d` extra bytes per row on top of `4d` FP32 and `d` codes.
- **Python SDK on tiny filtered sets:** each SDK call costs roughly 15–20 µs on top of the engine (ctypes, the JSON execution report, result objects), down from about 23 µs before this work. The Python runner measured only single queries on all cores (12 of the 36 cells; the 36-cell lead is for the Rust API). Through Python, Qenlo is ahead in every one of those 12 cells, but on the smallest filters the lead shrinks, down to 1.35× on NYTimes user+ts50 (37.6k queries/s versus usearch's 27.9k on one core, on rows copied out in advance).
- **Hardware:** results are x86 with AVX-512 VNNI only. The AVX2 path was also measured on this CPU (`qenlo-avx2` rows). ARM64 builds and passes its tests under qemu-user (NEON kernels), but no speed is claimed for ARM, and no GPU was available. An earlier GPU test of a CUDA prototype that Qenlo doesn't ship was 1.29x slower than FAISS's GPU flat index (see [highlights](highlights.md)); that is a different benchmark from this CPU one.
- **HNSW / approximate search** was out of scope after the goal was set to exact filtered search, so no ANN quality or build-time claim is made.

## Reproducing

Scripts are in [`benchmarks/exact-filtered/`](../benchmarks/exact-filtered/): `exact_prep.py` builds the workload and FP64 ground truth from an ann-benchmarks dataset, `run_exact.sh` runs each system and appends rows to `results.jsonl`, `final_table.py` builds the tables above. Build `cargo build --release -p qenlo-core --examples` and `-p qenlo-ffi` first. Qdrant needs a running server on gRPC port 6334.
