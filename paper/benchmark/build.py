"""Build the benchmark paper: tables from build/data.json, written into paper.src.html.

    python paper/benchmark/data.py
    python paper/benchmark/figures.py
    python paper/benchmark/build.py        # writes paper/benchmark/index.html

The PDF is printed from index.html by print_pdf.mjs.
"""
import collections
import json
import pathlib
import re
import statistics

HERE = pathlib.Path(__file__).resolve().parent
DATA = json.loads((HERE / "build/data.json").read_text(encoding="utf-8"))

NAME = {
    "qenlo": "Qenlo",
    "faiss-flat": "FAISS",
    "usearch-exact": "usearch",
    "qdrant-edge": "Qdrant Edge",
    "qdrant-grpc": "Qdrant (gRPC)",
    "numpy-1thread": "NumPy",
    "lancedb": "LanceDB",
    "sqlite-vec": "sqlite-vec",
    "duckdb": "DuckDB",
}
ORDER = list(NAME)
FILTERS = ["none", "ts50", "ts10", "ts1", "user0.1", "user+ts50"]
FILTER_LABEL = {
    "none": "No filter",
    "ts50": "50% time window",
    "ts10": "10% time window",
    "ts1": "1% time window",
    "user0.1": "One user",
    "user+ts50": "One user, 50% window",
}
FILTER_RULE = {
    "none": "every row",
    "ts50": "timestamp in a window holding 50% of rows",
    "ts10": "timestamp in a window holding 10% of rows",
    "ts1": "timestamp in a window holding 1% of rows",
    "user0.1": "user id equals one of 1,000 values",
    "user+ts50": "one user, with timestamp in the 50% window",
}
MODES = ["1t", "all", "tput"]
MODE_LABEL = {"1t": "One query, one core", "all": "One query, all cores", "tput": "Batched throughput"}
SHORT_MODE = {"1t": "One core", "all": "All cores", "tput": "Batched"}
DATASETS = {"nytimes": ("NYTimes", 289761, 256), "glove": ("GloVe", 1183514, 100)}


def cells(**kw):
    return [c for c in DATA["cells"] if all(c[k] == v for k, v in kw.items())]


def one(ds, flt, mode):
    return cells(dataset=ds, filter=flt, mode=mode)[0]


def n(v):
    if v >= 100:
        return f"{v:,.0f}"
    if v >= 10:
        return f"{v:.1f}"
    return f"{v:.2f}"


def table_datasets():
    head = "<tr><th>Filter</th><th>Rows kept</th><th class=num>NYTimes rows</th><th class=num>%</th><th class=num>GloVe rows</th><th class=num>%</th></tr>"
    body = []
    for f in FILTERS:
        tds = [f"<td>{FILTER_LABEL[f]}</td><td>{FILTER_RULE[f]}</td>"]
        for ds in ["nytimes", "glove"]:
            e = one(ds, f, "1t")["eligible"]
            total = DATASETS[ds][1]
            pct = 100 * e / total
            tds.append(f"<td class=num>{e:,}</td><td class=num>{pct:.3g}</td>")
        body.append("<tr>" + "".join(tds) + "</tr>")
    return f"<table><thead>{head}</thead><tbody>{''.join(body)}</tbody></table>"


def table_summary():
    head = (
        "<tr><th>Dataset</th><th>Mode</th><th class=num>Setups won</th><th class=num>Smallest lead</th>"
        "<th class=num>Median lead</th><th class=num>Largest lead</th><th>Most common runner-up</th></tr>"
    )
    body = []
    for ds in ["nytimes", "glove"]:
        for m in MODES:
            cs = cells(dataset=ds, mode=m)
            leads = [c["lead"] for c in cs]
            counts = collections.Counter(c["rival"]["system"] for c in cs).most_common()
            top = [s for s, k in counts if k == counts[0][1]]
            rivals = (" and ".join(NAME[s] for s in top), counts[0][1])
            body.append(
                f"<tr><td>{DATASETS[ds][0]}</td><td>{MODE_LABEL[m]}</td><td class=num>{sum(l > 1 for l in leads)} of {len(cs)}</td>"
                f"<td class=num>{min(leads):.1f}×</td><td class=num>{statistics.median(leads):.1f}×</td>"
                f"<td class=num>{max(leads):.1f}×</td><td>{rivals[0]} ({rivals[1]} of {len(cs)}{" each" if " and " in rivals[0] else ""})</td></tr>"
            )
    allleads = [c["lead"] for c in DATA["cells"]]
    body.append(
        f"<tr class=total><td colspan=2>All setups</td><td class=num>{sum(l > 1 for l in allleads)} of 36</td>"
        f"<td class=num>{min(allleads):.1f}×</td><td class=num>{statistics.median(allleads):.1f}×</td>"
        f"<td class=num>{max(allleads):.1f}×</td><td></td></tr>"
    )
    return f"<table><thead>{head}</thead><tbody>{''.join(body)}</tbody></table>"


def table_appendix(ds):
    systems = [s for s in ORDER[1:] if any(s in c["pool"] for c in cells(dataset=ds))]
    head = (
        "<tr><th>Filter</th><th>Mode</th><th class=num>Qenlo (Rust API)</th><th class=num>Qenlo (Python SDK)</th>"
        + "".join(f"<th class=num>{NAME[s]}</th>" for s in systems)
        + "</tr>"
    )
    body = []
    for f in FILTERS:
        for m in MODES:
            c = one(ds, f, m)
            best = max(v["qps"] for v in c["pool"].values())
            q = c["qenlo"]
            py = c["qenlo_py"]
            rng = lambda r: f"<br><small>{n(r[0])}–{n(r[1])}</small>"
            tds = [
                f"<td>{FILTER_LABEL[f]}</td><td>{SHORT_MODE[m]}</td>",
                f"<td class=num><b>{n(c['qenlo_med'])}</b>{rng(q)}</td>",
                f"<td class=num>{n(c['qenlo_py_med'])}{rng(py)}</td>" if py else "<td class=num>·</td>",
            ]
            for s in systems:
                v = c["pool"].get(s)
                if v is None:
                    tds.append("<td class=num>·</td>")
                else:
                    cls = " class='num best'" if v["qps"] == best else " class=num"
                    sup = "<sup>1</sup>" if v["one_core"] else ""
                    tds.append(f"<td{cls}>{n(v['qps'])}{sup}</td>")
            body.append("<tr>" + "".join(tds) + "</tr>")
    return f"<table class=wide><thead>{head}</thead><tbody>{''.join(body)}</tbody></table>"


def table_ingest():
    rows = [("qenlo", "Qenlo (Rust batch API)"), ("qenlo_py", "Qenlo (Python SDK)")]
    rows += [(s, NAME[s]) for s in ["faiss-flat", "duckdb", "lancedb", "sqlite-vec", "qdrant-edge", "qdrant-grpc"]]
    head = "<tr><th>System</th><th class=num>NYTimes (s)</th><th class=num>GloVe (s)</th></tr>"
    body = []
    for key, label in rows:
        tds = [f"<td>{label}</td>"]
        for ds in ["nytimes", "glove"]:
            v = DATA["ingest"][ds].get(key)
            tds.append(f"<td class=num>{v:.2f}</td>" if v is not None else "<td class=num>·</td>")
        body.append("<tr>" + "".join(tds) + "</tr>")
    return f"<table><thead>{head}</thead><tbody>{''.join(body)}</tbody></table>"


def sensitivity():
    """Recompute nested subsets using the same per-cell rival and median over repeats."""
    groups = [
        ("All setups", cells()),
        ("Metadata filters only", [c for c in cells() if c["filter"] != "none"]),
        ("One core or batched", [c for c in cells() if c["mode"] != "all"]),
        ("Both restrictions", [c for c in cells() if c["filter"] != "none" and c["mode"] != "all"]),
    ]
    rows = []
    for label, group in groups:
        leads = [c["lead"] for c in group]
        rivals = [len(c["pool"]) for c in group]
        values = [f"{sum(x > 1 for x in leads)}/{len(group)}", f"{min(rivals)}–{max(rivals)}",
                  *(f"{x:.2f}×" for x in (min(leads), statistics.median(leads), max(leads)))]
        rows.append(f"<tr><td>{label}</td>" + "".join(f"<td class=num>{v}</td>" for v in values) + "</tr>")
    return ("<table><thead><tr><th>Included setups</th><th class=num>Wins</th><th class=num>Rivals</th>"
            "<th class=num>Min</th><th class=num>Median</th><th class=num>Max</th></tr></thead>"
            "<tbody>" + "".join(rows) + "</tbody></table>")


KEEP_TOGETHER = ("sqlite-vec", "Qdrant Edge", "Qdrant (gRPC)", "AVX-512", "AVX2",
                 "FP64", "ANN-Benchmarks", "Big-ANN", "NeurIPS'23", "IVF-PQ", "NYTimes", "GloVe")


def keep_together(html):
    """Wrap product and model names in nowrap spans so they do not split at hyphens."""
    def wrap(chunk):
        for name in KEEP_TOGETHER:
            chunk = chunk.replace(name, f'<span class="nw">{name}</span>')
        return chunk

    head, body = html.split("<body>", 1)
    body, tail = body.split("</body>", 1)
    parts = re.split(r"(<[^>]+>)", body)
    return head + "<body>" + "".join(p if p.startswith("<") else wrap(p) for p in parts) + "</body>" + tail


def main():
    src = (HERE / "paper.src.html").read_text(encoding="utf-8")
    for marker, html in {
        "<!--TABLE:sensitivity-->": sensitivity(),
        "<!--TABLE:datasets-->": table_datasets(),
        "<!--TABLE:summary-->": table_summary(),
        "<!--TABLE:ingest-->": table_ingest(),
        "<!--TABLE:appendix-nytimes-->": table_appendix("nytimes"),
        "<!--TABLE:appendix-glove-->": table_appendix("glove"),
    }.items():
        assert marker in src, marker
        src = src.replace(marker, f"<div class=table-wrap>{html}</div>")
    src = keep_together(src)
    (HERE / "index.html").write_text(src, encoding="utf-8")
    print("wrote", HERE / "index.html")


if __name__ == "__main__":
    main()
