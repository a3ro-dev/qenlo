"""Draw the benchmark paper's figures from build/data.json.

    python paper/benchmark/data.py && python paper/benchmark/figures.py

Writes SVG (text as paths, so no font is needed to view them) and PNG into
paper/benchmark/figures/.
"""
import json
import math
import pathlib
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.colors import LinearSegmentedColormap
from matplotlib.lines import Line2D

HERE = pathlib.Path(__file__).resolve().parent
DATA = json.loads((HERE / "build/data.json").read_text())
DARK = "--dark" in sys.argv  # dark versions for the website, which has a dark background
PHONE = False  # set per pass in __main__: the website also gets narrow, stacked "-m" versions for phones
OUT = HERE.parents[1] / "site/public/figures" if DARK else HERE / "figures"
OUT.mkdir(parents=True, exist_ok=True)

INK = "#e9e5db" if DARK else "#191919"
INK2 = "#a3a39c" if DARK else "#666666"
GRID = "#2b2e33" if DARK else "#e6e6e6"
SURFACE = "#17191c" if DARK else "#ffffff"
MUTED_BAR = "#4a4e55" if DARK else "#c4c4c4"

# One colour per system, in the palette's fixed order. A system keeps its colour in every figure.
LIGHT = ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647", "#8a8a8a"]
DARKP = ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23", "#9887ef", "#eb6263", "#8a8a8a"]
_P = DARKP if DARK else LIGHT
SYSTEMS = [
    ("qenlo", "Qenlo", _P[0], "o"),
    ("faiss-flat", "FAISS", _P[1], "s"),
    ("usearch-exact", "usearch", _P[2], "D"),
    ("qdrant-edge", "Qdrant Edge", _P[3], "^"),
    ("qdrant-grpc", "Qdrant (gRPC)", _P[4], "v"),
    ("numpy-1thread", "NumPy", _P[5], "P"),
    ("lancedb", "LanceDB", _P[6], "X"),
    ("sqlite-vec", "sqlite-vec", _P[7], "h"),
    ("duckdb", "DuckDB", _P[8], "*"),
]
NAME = {k: n for k, n, _, _ in SYSTEMS}
COLOR = {k: c for k, _, c, _ in SYSTEMS}
MARK = {k: m for k, _, _, m in SYSTEMS}

FILTERS = ["none", "ts50", "ts10", "ts1", "user0.1", "user+ts50"]
FILTER_LABEL = {
    "none": "No filter",
    "ts50": "50% window",
    "ts10": "10% window",
    "ts1": "1% window",
    "user0.1": "One user (0.1%)",
    "user+ts50": "User, 50% window",
}
MODES = ["1t", "all", "tput"]
MODE_LABEL = {"1t": "One query, one core", "all": "One query, all cores", "tput": "Batched throughput"}
DATASET_LABEL = {"nytimes": "NYTimes (290k × 256)", "glove": "GloVe (1.18M × 100)"}

plt.rcParams.update(
    {
        "font.family": "Inter",
        "font.size": 9,
        "text.color": INK,
        "axes.labelcolor": INK2,
        "axes.edgecolor": "#55595f" if DARK else "#bdbdbd",
        "axes.linewidth": 0.8,
        "axes.titlesize": 9.5,
        "axes.titleweight": "medium",
        "axes.titlecolor": INK,
        "axes.titlelocation": "left",
        "axes.spines.top": False,
        "axes.spines.right": False,
        "xtick.color": INK2,
        "ytick.color": INK2,
        "xtick.labelsize": 8,
        "ytick.labelsize": 8,
        "legend.fontsize": 8,
        "legend.frameon": False,
        "svg.fonttype": "path",
        "figure.facecolor": SURFACE,
        "axes.facecolor": SURFACE,
    }
)


def cell(ds, flt, mode):
    for c in DATA["cells"]:
        if c["dataset"] == ds and c["filter"] == flt and c["mode"] == mode:
            return c
    raise KeyError((ds, flt, mode))


def save(fig, name):
    if PHONE:
        name += "-m"
    fig.savefig(OUT / f"{name}.svg", bbox_inches="tight", pad_inches=0.04)
    if not DARK and not PHONE:
        fig.savefig(OUT / f"{name}.png", dpi=200, bbox_inches="tight", pad_inches=0.04)
    plt.close(fig)


def grid(ax, axis="y"):
    ax.grid(True, axis=axis, color=GRID, linewidth=0.6, zorder=0)
    ax.set_axisbelow(True)


def plain_log(ax):
    ax.xaxis.set_major_formatter(matplotlib.ticker.FuncFormatter(lambda v, _: f"{v:g}"))
    ax.xaxis.set_minor_formatter(matplotlib.ticker.NullFormatter())
    ax.tick_params(which="minor", length=0)


def fmt_qps(v):
    if v >= 1e6:
        return f"{v / 1e6:.1f}M"
    if v >= 1e3:
        return f"{v / 1e3:g}k"
    return f"{v:.0f}"


# Figure 1: single queries on one core with no filter, every system.
def pair(height=2.7):
    """Two panels side by side, or stacked on phones."""
    if PHONE:
        return plt.subplots(2, 1, figsize=(3.6, height * 2.05), gridspec_kw={"hspace": 0.62})
    return plt.subplots(1, 2, figsize=(7.2, height), gridspec_kw={"wspace": 0.55})


def fig_overview():
    fig, axes = pair()
    for ax, ds in zip(axes, ["nytimes", "glove"]):
        c = cell(ds, "none", "1t")
        rows = [("qenlo", c["qenlo_med"])] + [(s, v["qps"]) for s, v in c["others"].items()]
        rows.sort(key=lambda r: r[1])
        y = range(len(rows))
        ax.barh(
            list(y),
            [v for _, v in rows],
            height=0.62,
            color=[COLOR["qenlo"] if s == "qenlo" else MUTED_BAR for s, _ in rows],
            zorder=2,
        )
        for i, (s, v) in enumerate(rows):
            ax.text(v * 1.08, i, f"{v:.0f}", va="center", fontsize=8, color=INK)
        ax.set_yticks(list(y), [NAME[s] for s, _ in rows])
        ax.set_xscale("log")
        ax.set_xlim(2, max(v for _, v in rows) * 3)
        plain_log(ax)
        ax.set_xlabel("Queries per second (log scale)")
        ax.set_title(DATASET_LABEL[ds])
        ax.tick_params(axis="y", length=0)
        grid(ax, "x")
    save(fig, "fig1-overview")


# Figure 2: lead over the fastest other system, all 36 setups.
def luminance(rgb):
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def fig_heatmap():
    ramp = ["#cce3fd", "#9ac6f7", "#5ea3ee", "#257de0", "#1a5fb4", "#0e3d7e"]
    if DARK:
        ramp = ["#1b3150", "#1f4a7d", "#2766ad", "#338ced", "#7db6f2", "#cfe4fb"]
    cmap = LinearSegmentedColormap.from_list("blue", ramp)
    if PHONE:
        fig, axes = plt.subplots(2, 1, figsize=(3.6, 6.4), gridspec_kw={"hspace": 0.32})
    else:
        fig, axes = plt.subplots(1, 2, figsize=(7.2, 3.0), gridspec_kw={"wspace": 0.08})
    lo, hi = math.log(1.5), math.log(14)
    for k, (ax, ds) in enumerate(zip(axes, ["nytimes", "glove"])):
        z = [[math.log(cell(ds, f, m)["lead"]) for m in MODES] for f in FILTERS]
        ax.imshow(z, cmap=cmap, vmin=lo, vmax=hi, aspect="auto")
        for i, f in enumerate(FILTERS):
            for j, m in enumerate(MODES):
                c = cell(ds, f, m)
                v = c["lead"]
                # Pick whichever text colour has the higher WCAG contrast against this cell.
                lum = luminance(cmap((math.log(v) - lo) / (hi - lo))[:3])
                dark = (1.05) / (lum + 0.05) > (lum + 0.05) / (luminance((0.098, 0.098, 0.098)) + 0.05)
                ax.text(j, i - 0.12, f"{v:.1f}×", ha="center", va="center", fontsize=9.5,
                        fontweight="medium", color="#ffffff" if dark else "#191919")
                ax.text(j, i + 0.24, f"vs {NAME[c['rival']['system']]}", ha="center", va="center",
                        fontsize=7.0 if PHONE else 6.6, color="#ffffff" if dark else "#333333")
        ax.set_xticks(range(3), ["One core", "All cores", "Batched"])
        ax.xaxis.tick_top()
        ax.tick_params(length=0)
        ax.set_yticks(range(6), [FILTER_LABEL[f] for f in FILTERS] if k == 0 or PHONE else [])
        for s in ax.spines.values():
            s.set_visible(False)
        ax.set_xticks([x + 0.5 for x in range(2)], minor=True)
        ax.set_yticks([y + 0.5 for y in range(5)], minor=True)
        ax.grid(which="minor", color=SURFACE, linewidth=2)
        ax.tick_params(which="minor", length=0)
        ax.set_title(DATASET_LABEL[ds], pad=22)
    save(fig, "fig2-lead-heatmap")


# Figure 3: QPS against the number of rows that pass the filter.
def fig_selectivity():
    if PHONE:  # modes down the page, datasets side by side
        fig, axes = plt.subplots(3, 2, figsize=(3.7, 7.4), gridspec_kw={"hspace": 0.62, "wspace": 0.38})
    else:
        fig, axes = plt.subplots(2, 3, figsize=(7.2, 5.0), gridspec_kw={"hspace": 0.5, "wspace": 0.32})
    seen = {}
    for r, ds in enumerate(["nytimes", "glove"]):
        for col, mode in enumerate(MODES):
            ax = axes[col][r] if PHONE else axes[r][col]
            cs = [cell(ds, f, mode) for f in FILTERS]
            xs = [c["eligible"] for c in cs]
            systems = sorted({s for c in cs for s in c["others"]}, key=lambda s: list(NAME).index(s))
            for s in systems:
                pts = [(c["eligible"], c["others"][s]["qps"]) for c in cs if s in c["others"]]
                pts.sort()
                h, = ax.plot([p[0] for p in pts], [p[1] for p in pts], color=COLOR[s], marker=MARK[s],
                             markersize=4, linewidth=1.3, zorder=3)
                seen[s] = h
            h, = ax.plot(xs, [c["qenlo_med"] for c in cs], color=COLOR["qenlo"], marker="o", markersize=5,
                         linewidth=2.2, zorder=4)
            seen["qenlo"] = h
            if mode == "all":
                h, = ax.plot(xs, [c["qenlo_py_med"] for c in cs], color=COLOR["qenlo"], marker="o",
                             markersize=3.5, linewidth=1.3, linestyle=(0, (3, 2)), zorder=4)
                seen["qenlo_py"] = h
            ax.set_xscale("log")
            ax.set_yscale("log")
            ax.invert_xaxis()
            grid(ax, "both")
            if PHONE:
                ax.set_title(f"{DATASET_LABEL[ds].split(' ')[0]}, {MODE_LABEL[mode].lower()}", fontsize=7.6)
                ax.tick_params(labelsize=7)
                if r == 0:
                    ax.set_ylabel("Queries per second", fontsize=7.4)
                if col == 2:
                    ax.set_xlabel("Rows that pass", fontsize=7.4)
            else:
                ax.set_title(MODE_LABEL[mode], fontsize=8.6)
                if col == 0:
                    ax.set_ylabel(f"{DATASET_LABEL[ds]}\nqueries per second")
                if r == 1:
                    ax.set_xlabel("Rows that pass the filter")
            ax.yaxis.set_major_formatter(matplotlib.ticker.FuncFormatter(lambda v, _: fmt_qps(v)))
            ax.xaxis.set_major_formatter(matplotlib.ticker.FuncFormatter(lambda v, _: fmt_qps(v)))
            ax.tick_params(which="minor", length=0)
            ax.xaxis.set_minor_formatter(matplotlib.ticker.NullFormatter())
            ax.yaxis.set_minor_formatter(matplotlib.ticker.NullFormatter())
    order = ["qenlo", "qenlo_py"] + [k for k, *_ in SYSTEMS[1:]]
    labels = {"qenlo": "Qenlo (Rust)", "qenlo_py": "Qenlo (Python SDK)", **NAME}
    labels["qenlo"] = "Qenlo (Rust API)"
    hs = [seen[k] for k in order if k in seen]
    fig.legend(hs, [labels[k] for k in order if k in seen], loc="upper center", ncol=2 if PHONE else 5,
               bbox_to_anchor=(0.5, 0.03 if PHONE else 0.01), handlelength=2.2, columnspacing=1.2)
    save(fig, "fig3-selectivity")


# Figure 4: latency, median and 99th percentile, single queries on one core.
def fig_latency():
    fig, axes = pair()
    for ax, flt in zip(axes, ["none", "user0.1"]):
        c = cell("nytimes", flt, "1t")
        rows = [("qenlo", c["qenlo_p50"], c["qenlo_p99"])]
        rows += [(s, v["p50"], v["p99"]) for s, v in c["others"].items() if v.get("p50")]
        rows.sort(key=lambda r: -r[1])
        for i, (s, p50, p99) in enumerate(rows):
            col = COLOR[s]
            ax.plot([p50, p99], [i, i], color=col, linewidth=2, solid_capstyle="round", zorder=2)
            ax.plot([p50], [i], marker="o", color=col, markersize=6, zorder=3,
                    markeredgecolor=SURFACE, markeredgewidth=1.2)
            ax.plot([p99], [i], marker="o", color=SURFACE, markersize=5, zorder=3,
                    markeredgecolor=col, markeredgewidth=1.4)
            ax.text(p99 * 1.6, i, f"{p50:.3g} / {p99:.3g} ms", va="center", fontsize=7.4, color=INK2)
        ax.set_yticks(range(len(rows)), [NAME[s] for s, *_ in rows])
        ax.set_xscale("log")
        lo = min(r[1] for r in rows) / 2
        ax.set_xlim(lo, max(r[2] for r in rows) * 12)
        plain_log(ax)
        ax.set_xlabel("Milliseconds per query (log scale)")
        ax.set_title(f"NYTimes, {FILTER_LABEL[flt].lower()}" if flt != "none" else "NYTimes, no filter")
        ax.tick_params(axis="y", length=0)
        grid(ax, "x")
    handles = [
        Line2D([], [], marker="o", color=INK2, linestyle="", markersize=6, label="Median (p50)"),
        Line2D([], [], marker="o", color=SURFACE, markeredgecolor=INK2, linestyle="", markersize=5,
               label="99th percentile"),
    ]
    fig.legend(handles=handles, loc="upper center", ncol=2, bbox_to_anchor=(0.5, 0.0 if PHONE else -0.02))
    save(fig, "fig4-latency")


# Figure 5: ingest time.
def fig_ingest():
    fig, axes = pair()
    for ax, ds in zip(axes, ["nytimes", "glove"]):
        ing = DATA["ingest"][ds]
        rows = sorted(((s, v) for s, v in ing.items() if s not in ("qenlo_py", "qenlo_avx2")), key=lambda r: -r[1])
        names = {**NAME}
        for i, (s, v) in enumerate(rows):
            ax.barh(i, v, height=0.62, color=COLOR["qenlo"] if s == "qenlo" else MUTED_BAR, zorder=2)
            ax.text(v + max(ing.values()) * 0.02, i, f"{v:.2f} s", va="center", fontsize=8)
        ax.set_yticks(range(len(rows)), [names[s] for s, _ in rows])
        ax.set_xlim(0, max(ing.values()) * 1.22)
        ax.set_xlabel("Seconds to load and index (lower is better)")
        ax.set_title(DATASET_LABEL[ds])
        ax.tick_params(axis="y", length=0)
        grid(ax, "x")
    save(fig, "fig5-ingest")


# Figure 6: robustness. Each dot is one setup; x is the slowest Qenlo repeat over the fastest repeat
# of the fastest other system, so a dot right of 1 means Qenlo led in every repeat.
def fig_robustness():
    fig, ax = plt.subplots(figsize=(3.6, 2.9) if PHONE else (7.2, 2.4))
    series = [
        ("Qenlo, AVX-512 VNNI build (main result)", "qenlo", COLOR["qenlo"]),
        ("Qenlo, AVX2-only build", "qenlo_avx2", COLOR["faiss-flat"]),
        ("Qenlo through the Python SDK", "qenlo_py", COLOR["usearch-exact"]),
    ]
    for row, (label, key, col) in enumerate(series):
        vals = []
        for c in DATA["cells"]:
            q = c.get(key)
            if not q:
                continue
            vals.append(min(q) / c["rival"]["hi"])  # worst repeat against the rival's best
        vals.sort()
        jitter = [((i * 37) % 11 - 5) * 0.035 for i in range(len(vals))]
        ax.scatter(vals, [row + j for j in jitter], s=22, color=col, edgecolor=SURFACE, linewidth=0.8,
                   zorder=3)
        wins = sum(v > 1 for v in vals)
        note = f"{wins} of {len(vals)} ahead · smallest {vals[0]:.2f}×"
        if PHONE:  # label each row above its dots; there is no room beside them
            short = {"qenlo": "Main build", "qenlo_avx2": "AVX2-only build", "qenlo_py": "Python SDK"}[key]
            ax.text(0.72, row - 0.42, f"{short}: {note}", fontsize=7.2, color=INK, va="center", zorder=4,
                    bbox=dict(facecolor=SURFACE, edgecolor="none", pad=1.0))
        else:
            ax.text(16.5, row, note, va="center", fontsize=8, color=INK)
    ax.axvline(1, color=INK, linewidth=1, zorder=2)
    ax.text(1.03, 2.55, "level with the fastest" if PHONE else "level with the fastest other system",
            fontsize=7.4, color=INK2)
    ax.set_xscale("log")
    ax.set_xlim(0.7, 16)
    ax.set_xticks([1, 2, 4, 8, 16], ["1×", "2×", "4×", "8×", "16×"])
    ax.set_ylim(2.7, -0.75 if PHONE else -0.6)
    ax.set_yticks(range(3), [] if PHONE else [s[0] for s in series])
    ax.tick_params(axis="y", length=0)
    ax.set_xlabel("Speed relative to the fastest other system\n(log scale)" if PHONE else
                  "Speed relative to the fastest other system in the same setup (log scale)")
    grid(ax, "x")
    save(fig, "fig6-robustness")


if __name__ == "__main__":
    for PHONE in ([False, True] if DARK else [False]):
        fig_overview()
        fig_heatmap()
        fig_selectivity()
        fig_latency()
        fig_ingest()
        fig_robustness()
    print(sorted(p.name for p in OUT.iterdir()))
