"""Draw the exact filtered search charts from the tables in the results doc.

    python benchmarks/exact-filtered/charts.py

Reads the results doc and paper/benchmark/build/data.json, and writes PNGs to docs/img/. Every number
comes from those; Qenlo uses the low end of its range, so the charts never show
more than the slowest Qenlo run.
"""

import json
import pathlib

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
DOC = ROOT / "docs/results-2026-12-12-exact-filtered.md"
OUT = ROOT / "docs/img"

BLUE, ORANGE, AQUA = "#257de0", "#f47230", "#00b894"
INK, INK2, GRID = "#191919", "#666666", "#e5e5e5"
FILTERS = ["none", "ts50", "ts10", "ts1", "user0.1", "user+ts50"]
MODES = ["single, 1 thread", "single, all cores", "throughput, 4 threads"]


def low(cell):
    """Low end of a range like '3,860–4,095', or None for '–'."""
    cell = cell.strip()
    if cell in ("–", "-", ""):
        return None
    return float(cell.split("–")[0].replace(",", ""))


def other(cell):
    """'faiss-flat 766' -> ('faiss-flat', 766.0)."""
    name, value = cell.strip().rsplit(" ", 1)
    return name, float(value.replace(",", ""))


def tables():
    text = DOC.read_text(encoding="utf-8")
    out = {}
    for title, dataset in (("#### NYTimes", "NYTimes, 290k × 256"), ("#### GloVe", "GloVe, 1.18M × 100")):
        block = text.split(title, 1)[1].split("\n\n", 2)[1]
        rows = {}
        for line in block.splitlines()[2:]:
            cells = [c.strip() for c in line.strip("|").split("|")]
            filt, _eligible, mode, rust, py, best, _runner = cells
            rows[(filt, mode)] = (low(rust), low(py), other(best))
        out[dataset] = rows
    return out


def style(ax):
    for side in ("top", "right"):
        ax.spines[side].set_visible(False)
    for side in ("left", "bottom"):
        ax.spines[side].set_color(GRID)
    ax.tick_params(colors=INK2, labelsize=9)
    ax.yaxis.grid(True, color=GRID, linewidth=0.8)
    ax.set_axisbelow(True)


def single_all_cores(data):
    fig, axes = plt.subplots(1, 2, figsize=(12, 4.6), dpi=150)
    width = 0.27
    for ax, (dataset, rows) in zip(axes, data.items()):
        xs = range(len(FILTERS))
        rust = [rows[(f, MODES[1])][0] for f in FILTERS]
        py = [rows[(f, MODES[1])][1] for f in FILTERS]
        best = [rows[(f, MODES[1])][2][1] for f in FILTERS]
        for offset, values, color, label in (
            (-width - 0.02, rust, BLUE, "Qenlo, Rust API"),
            (0, py, AQUA, "Qenlo, Python SDK"),
            (width + 0.02, best, ORANGE, "Fastest other system"),
        ):
            ax.bar([x + offset for x in xs], values, width, color=color, label=label)
        ax.set_yscale("log")
        ax.set_xticks(list(xs), FILTERS)
        ax.set_title(dataset, color=INK, fontsize=11, loc="left")
        ax.set_ylabel("queries per second (log scale)", color=INK2, fontsize=9)
        style(ax)
        for x, f in enumerate(FILTERS):
            name = rows[(f, MODES[1])][2][0]
            ax.annotate(name, (x + width + 0.02, best[x]), xytext=(0, 3), textcoords="offset points",
                        ha="center", va="bottom", fontsize=6.5, color=INK2, rotation=90)
    axes[0].legend(frameon=False, fontsize=9, loc="upper left")
    fig.suptitle("Exact top-10 search, one query at a time on all cores (recall 1.0 for every bar)",
                 color=INK, fontsize=12, x=0.01, ha="left")
    fig.text(0.01, 0.01, "4 vCPU Xeon 2.1 GHz (AVX-512 VNNI), no GPU. Qenlo bars are the slowest of two runs. "
             "Filter names: share of rows eligible (ts = timestamp range, user = one of 1,000 users).",
             fontsize=7.5, color=INK2)
    fig.tight_layout(rect=(0, 0.04, 1, 0.94))
    fig.savefig(OUT / "exact-filtered-qps.png")
    plt.close(fig)


# Leads come from the paper's data.json, which keeps unrounded QPS, so the chart matches the
# paper's heatmap; the doc's tables round QPS to whole numbers.
DATA = json.loads((ROOT / "paper/benchmark/build/data.json").read_text(encoding="utf-8"))
DATASET_KEY = {"NYTimes, 290k × 256": "nytimes", "GloVe, 1.18M × 100": "glove"}
MODE_KEY = dict(zip(MODES, ("1t", "all", "tput")))
LEADS = {(c["dataset"], c["filter"], c["mode"]): c["lead"] for c in DATA["cells"]}


def speedups(data):
    fig, axes = plt.subplots(1, 2, figsize=(12, 4.4), dpi=150, sharey=True)
    width = 0.27
    colors = (BLUE, ORANGE, AQUA)
    for ax, (dataset, rows) in zip(axes, data.items()):
        for m, (mode, color) in enumerate(zip(MODES, colors)):
            ratios = [LEADS[(DATASET_KEY[dataset], f, MODE_KEY[mode])] for f in FILTERS]
            xs = [x + (m - 1) * (width + 0.02) for x in range(len(FILTERS))]
            ax.bar(xs, ratios, width, color=color, label=mode)
            for x, r in zip(xs, ratios):
                ax.annotate(f"{r:.1f}x", (x, r), xytext=(0, 2), textcoords="offset points",
                            ha="center", va="bottom", fontsize=6.5, color=INK2)
        ax.axhline(1, color=INK2, linewidth=0.8)
        ax.set_xticks(range(len(FILTERS)), FILTERS)
        ax.set_title(dataset, color=INK, fontsize=11, loc="left")
        style(ax)
    axes[0].set_ylabel("Qenlo ÷ fastest other system (×)", color=INK2, fontsize=9)
    handles, labels = axes[0].get_legend_handles_labels()
    fig.legend(handles, labels, frameon=False, fontsize=9, ncol=3, loc="upper left", bbox_to_anchor=(0.01, 0.93))
    fig.suptitle("How much faster Qenlo (Rust API) is than the fastest other system, all 36 setups",
                 color=INK, fontsize=12, x=0.01, ha="left")
    fig.text(0.01, 0.01, "Above the 1x line means Qenlo is faster. Same machine and settings as the results doc; "
             "Qenlo uses its slowest run.", fontsize=7.5, color=INK2)
    fig.tight_layout(rect=(0, 0.04, 1, 0.88))
    fig.savefig(OUT / "exact-filtered-speedup.png")
    plt.close(fig)


def ingest():
    # Median load times from the paper's data.json, in seconds; "·" where a system skipped a dataset.
    ing = DATA["ingest"]
    names = [("faiss-flat", "FAISS"), ("duckdb", "DuckDB"), ("qenlo", "Qenlo, Rust API"),
             ("qenlo_py", "Qenlo, Python SDK"), ("lancedb", "LanceDB"), ("sqlite-vec", "sqlite-vec"),
             ("qdrant-edge", "Qdrant Edge"), ("qdrant-grpc", "Qdrant, gRPC")]
    systems = [(label, ing["nytimes"].get(key), ing["glove"].get(key)) for key, label in names]
    fig, axes = plt.subplots(1, 2, figsize=(12, 3.6), dpi=150)
    for ax, idx, dataset in ((axes[0], 1, "NYTimes, 290k × 256"), (axes[1], 2, "GloVe, 1.18M × 100")):
        shown = sorted((s for s in systems if s[idx] is not None), key=lambda s: s[idx], reverse=True)
        names = [s[0] for s in shown]
        values = [s[idx] for s in shown]
        colors = [BLUE if n.startswith("Qenlo") else ORANGE for n in names]
        ax.barh(names, values, color=colors, height=0.6)
        ax.set_xscale("log")
        for y, v in enumerate(values):
            ax.annotate(f"{v:g} s", (v, y), xytext=(3, 0), textcoords="offset points", va="center",
                        fontsize=8, color=INK2)
        ax.set_title(dataset, color=INK, fontsize=11, loc="left")
        ax.set_xlabel("seconds to load (log scale, lower is better)", color=INK2, fontsize=9)
        style(ax)
        ax.yaxis.grid(False)
        ax.xaxis.grid(True, color=GRID, linewidth=0.8)
    fig.suptitle("Ingest time: Qenlo is not the fastest (FAISS only copies normalized vectors, and DuckDB loads GloVe faster)",
                 color=INK, fontsize=11, x=0.01, ha="left")
    fig.tight_layout(rect=(0, 0, 1, 0.92))
    fig.savefig(OUT / "exact-filtered-ingest.png")
    plt.close(fig)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    data = tables()
    assert all(len(rows) == 18 for rows in data.values()), "expected 18 rows per dataset"
    single_all_cores(data)
    speedups(data)
    ingest()
    for name in ("exact-filtered-qps.png", "exact-filtered-speedup.png", "exact-filtered-ingest.png"):
        print(OUT / name)


if __name__ == "__main__":
    main()
