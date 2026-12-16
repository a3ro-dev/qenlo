# Qenlo

Qenlo is an embedded vector store. It runs inside your application, keeps its records in one durable file, applies your metadata filters *before* ranking, and returns exact nearest neighbours. There is no server to run and no network access.

Qenlo 1.0 is proprietary. Official binaries are free for noncommercial use and private prototyping. Source builds are prohibited. [Contact Akshat before commercial use](mailto:akshatsingh14372@outlook.com) for a signed agreement requiring 40% of the full gross revenue of each product built with Qenlo. [License](https://github.com/a3ro-dev/qenlo/blob/main/LICENSE). Performance numbers on this site are tied to the hardware they were measured on.

## Install

| Language | Command |
| --- | --- |
| Python | `pip install qenlo==1.0.0` |
| TypeScript | `npm install @a3ro.dev/qenlo@1.0.0` |

Download the [1.0 binaries and SHA256SUMS](https://github.com/a3ro-dev/qenlo/releases/tag/sdk-v1.0.0) for [Go](sdks/go.md), [Kotlin/JVM](sdks/kotlin.md), [Swift](sdks/swift.md) and [native C ABI clients](sdks/rust.md).

## Benchmark

In an open benchmark of exact top-10 search on one 4-vCPU Intel Xeon with AVX-512, Qenlo was the fastest of nine systems in all 36 setups: two datasets, six filters and three ways of running queries. Its smallest margin over the next system was 1.9×, its median 4.3×, and every answer matched a float64 reference. FAISS loads data faster, and an HNSW index is faster when some missed neighbours are acceptable.

Read the [benchmark paper](https://a3ro-dev.github.io/qenlo/paper/ ':ignore') for the design, every result and the limits, or the [results doc](results-2026-12-12-exact-filtered.md) for the raw tables. Older comparisons on other machines, losses included, are on the [highlights page](highlights.md).

## Qenlo and qenlo-memory

Qenlo is the core database, and these docs cover only Qenlo. [qenlo-memory](https://a3ro-dev.github.io/qenlo-memory/ ':ignore') is a separate product built on top of it, a local memory that coding agents share. It has its own repository and documentation.

## Where to go

<div class="card-grid">
<a href="#/quickstart"><strong>Quickstart</strong><span>Add records and run a filtered search.</span></a>
<a href="#/concepts"><strong>Core concepts</strong><span>Records, filters, exact search and the execution report.</span></a>
<a href="#/browser"><strong>Collection browser</strong><span>Inspect a collection from the terminal, web or desktop.</span></a>
<a href="#/use-cases"><strong>Use cases</strong><span>Where Qenlo fits, and where it does not.</span></a>
<a href="#/architecture"><strong>Architecture</strong><span>Storage, recovery, derived indexes and routing.</span></a>
<a href="#/trade-offs"><strong>Trade-offs</strong><span>Memory, CPU versus GPU, and when to use something else.</span></a>
</div>

## What is new in this release

- Large exact CPU scans score compact int8 codes first, keep every row whose error bound could reach the top k, and rescore those in FP64, so they read about a quarter of the bytes. Kernels: AVX-512 VNNI, AVX2, ARM NEON, and a portable fallback.
- On one 4 vCPU Xeon, Qenlo was the fastest of the systems tested at exact filtered top-10 search in all 36 setups. See [exact filtered search](results-2026-12-12-exact-filtered.md) for the method and limits.
- Builds and tests run on Linux, macOS and Windows on x64 and ARM64, plus Android and iOS, on every pull request.
- Results are unchanged: every mode is checked against an FP64 reference, and a scale check compared 3,200 results up to 4M rows with an independent brute force.

Full notes are in the [changelog](https://github.com/a3ro-dev/qenlo/blob/main/CHANGELOG.md).

## Research

Qenlo ships with its evidence. The [benchmark paper](https://a3ro-dev.github.io/qenlo/paper/ ':ignore') compares Qenlo with eight other systems on exact filtered search, and the older [GPU kernel paper](https://github.com/a3ro-dev/qenlo/blob/main/paper/archive/qenlo-kernel-paper-2026-10.pdf) studies GPU power states. The [benchmark protocol](benchmark-protocol.md), [measured results](results-2026-08-28.md) and [verification record](verification.md) say exactly what was run, where, and what it does not show.
