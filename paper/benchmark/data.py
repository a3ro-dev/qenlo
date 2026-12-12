"""Reduce benchmarks/exact-filtered/results.jsonl to the numbers the benchmark paper uses.

    python paper/benchmark/data.py      # writes paper/benchmark/build/data.json

Selection rules (the same as benchmarks/exact-filtered/final_table.py and the site):
- Only rows with tie-aware recall@10 >= 0.999 count.
- Qenlo: run r7 (final code), every repeat kept so the paper can show a range. Its throughput
  column is the batch API.
- Every other system: its best QPS in runs r4 and r5. usearch's GloVe cells come from r5 and the
  rest from r4; the one cell run in both uses the faster.
- Lead = Qenlo's slower r7 run divided by the fastest other system. In the "all cores" column,
  a system's one-core result also counts, because an engine is free to use fewer cores.
"""
import collections
import json
import pathlib
import statistics

ROOT = pathlib.Path(__file__).resolve().parents[2]
SRC = ROOT / "benchmarks/exact-filtered/results.jsonl"
OUT = pathlib.Path(__file__).resolve().parent / "build"

DATASETS = {"nytimes-256": "nytimes", "glove-100": "glove"}
FILTERS = ["none", "ts50", "ts10", "ts1", "user0.1", "user+ts50"]
MODES = ["1t", "all", "tput"]
QENLO = {"qenlo-vnni": "qenlo", "qenlo-py": "qenlo_py", "qenlo-avx2": "qenlo_avx2"}


def column(system, mode):
    if mode == "1t" and system != "qdrant-grpc":
        return "1t"
    if mode == "auto" or (system == "qdrant-grpc" and mode == "1t"):
        return "all"
    return "tput"


def main():
    rows = [json.loads(line) for line in SRC.open(encoding="utf-8")]
    cells = collections.defaultdict(lambda: {"qenlo": [], "qenlo_py": [], "qenlo_avx2": [], "others": {}})
    eligible, ingest = {}, collections.defaultdict(dict)
    for r in rows:
        ds = DATASETS[r["dataset"]]
        eligible[(ds, r["scenario"])] = r["eligible"]
        if r.get("recall", 0) < 0.999:
            continue
        key = (ds, r["scenario"], column(r["system"], r["mode"]))
        if r["system"] in QENLO:
            if r["run"] != "r7" or r["mode"] == "tput":
                continue
            cells[key][QENLO[r["system"]]].append(r)
            if r["system"] in ("qenlo-vnni", "qenlo-py") and r.get("ingest_s", -1) > 0:
                ingest[ds].setdefault(QENLO[r["system"]], []).append(r["ingest_s"])
            continue
        if r["system"] == "numpy" or r["run"] not in ("r4", "r5"):
            continue
        prev = cells[key]["others"].get(r["system"])
        if prev is None or r["qps"] > prev["qps"]:
            cells[key]["others"][r["system"]] = r
        if r.get("ingest_s", -1) > 0:
            ingest[ds].setdefault(r["system"], []).append(r["ingest_s"])

    out = []
    for ds in DATASETS.values():
        for f in FILTERS:
            for m in MODES:
                c = cells[(ds, f, m)]
                q = sorted(x["qps"] for x in c["qenlo"])
                slow = min(c["qenlo"], key=lambda x: x["qps"])
                others = {s: {"qps": r["qps"], "p50": r["p50_ms"], "p99": r["p99_ms"], "note": r.get("note", "")}
                          for s, r in c["others"].items()}
                pool = dict(others)
                if m == "all":  # a one-core result is a fair rival in the all-cores column
                    for s, r in cells[(ds, f, "1t")]["others"].items():
                        if s not in pool or r["qps"] > pool[s]["qps"]:
                            pool[s] = {"qps": r["qps"], "one_core": True}
                # "pool" is what the margin is computed against; tables show it so the underlined
                # number is always the rival.
                pool_out = {s: {"qps": v["qps"], "one_core": bool(v.get("one_core"))} for s, v in pool.items()}
                rival = max(pool.items(), key=lambda kv: kv[1]["qps"])
                out.append({
                    "dataset": ds, "filter": f, "mode": m, "eligible": eligible[(ds, f)],
                    "qenlo": [q[0], q[-1]], "qenlo_p50": slow["p50_ms"], "qenlo_p99": slow["p99_ms"],
                    "qenlo_py": sorted(x["qps"] for x in c["qenlo_py"]) or None,
                    "qenlo_avx2": sorted(x["qps"] for x in c["qenlo_avx2"]) or None,
                    "others": others,
                    "pool": pool_out,
                    "rival": {"system": rival[0], "qps": rival[1]["qps"], "one_core": bool(rival[1].get("one_core"))},
                    "lead": q[0] / rival[1]["qps"],
                })
    ing = {ds: {s: round(statistics.median(v), 2) for s, v in d.items()} for ds, d in ingest.items()}
    leads = sorted(c["lead"] for c in out)
    summary = {"setups": len(out), "wins": sum(c["lead"] > 1 for c in out), "min_lead": leads[0],
               "median_lead": statistics.median(leads), "max_lead": leads[-1]}
    OUT.mkdir(exist_ok=True)
    (OUT / "data.json").write_text(json.dumps({"cells": out, "ingest": ing, "summary": summary}, indent=1))
    # The website's results table reads the same numbers.
    site = [{k: c[k] for k in ("dataset", "filter", "mode", "eligible", "qenlo", "qenlo_py", "rival", "lead")}
            | {"others": {s: round(v["qps"], 1) for s, v in c["pool"].items()},
               "one_core": [s for s, v in c["pool"].items() if v["one_core"]]} for c in out]
    (ROOT / "site/src/data/results.json").write_text(json.dumps({"cells": site, "summary": summary}, indent=1))
    print(summary)


if __name__ == "__main__":
    main()
