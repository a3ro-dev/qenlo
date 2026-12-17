"""Reduce benchmarks/exact-filtered/results.jsonl to the numbers the benchmark paper uses.

    python paper/benchmark/data.py      # writes paper/benchmark/build/data.json

Selection rules (run r8, the same-session rerun; RUN=<label> picks another run):
- Every system, Qenlo included, ran in one session, five times over in a rotated order, with the same 20 warm-up
  queries and a timing window of at least one second per (filter, mode).
- Only rows with tie-aware recall@10 >= 0.999 count.
- Each system's value in a column is, per repeat, its fastest mode that belongs to the column (a one-core result
  also counts in the all-cores column, for every system), and the cell reports the median over the repeats with
  the min-max range. With five repeats the min-max range is a 94% distribution-free confidence interval for the
  median (1 - 2 * 0.5**5).
- Lead = Qenlo's median divided by the highest median among the other systems. lead_lo and lead_hi divide the ends
  of the two ranges (Qenlo's slowest repeat by the rival's fastest, and the reverse).
"""
import collections
import json
import os
import pathlib
import statistics

ROOT = pathlib.Path(__file__).resolve().parents[2]
SRC = ROOT / "benchmarks/exact-filtered/results.jsonl"
OUT = pathlib.Path(__file__).resolve().parent / "build"
RUN = os.environ.get("RUN", "r8")

DATASETS = {"nytimes-256": "nytimes", "glove-100": "glove"}
FILTERS = ["none", "ts50", "ts10", "ts1", "user0.1", "user+ts50"]
MODES = ["1t", "all", "tput"]
QENLO = {"qenlo-vnni": "qenlo", "qenlo-py": "qenlo_py", "qenlo-avx2": "qenlo_avx2"}


def columns(system, mode):
    """The paper columns a row counts in."""
    if system == "qdrant-grpc":  # a server answers each request with its own threads
        return ["all"] if mode == "1t" else ["tput"]
    if mode == "1t":
        return ["1t", "all"]
    if mode == "auto":
        return ["all"]
    return ["tput"]


def main():
    rows = [json.loads(line) for line in SRC.open(encoding="utf-8")]
    rows = [r for r in rows if r.get("run") == RUN]
    best = collections.defaultdict(dict)  # (ds, filter, column, system) -> {rep: row}
    eligible, ingest = {}, collections.defaultdict(lambda: collections.defaultdict(list))
    for r in rows:
        ds = DATASETS[r["dataset"]]
        eligible[(ds, r["scenario"])] = r["eligible"]
        if r.get("ingest_s", -1) > 0 and r["scenario"] == "none" and r["mode"] in ("1t", "auto"):
            ingest[ds][QENLO.get(r["system"], r["system"])].append(r["ingest_s"])
        if r.get("recall", 0) < 0.999:
            continue
        for col in columns(r["system"], r["mode"]):
            slot = best[(ds, r["scenario"], col, r["system"])]
            if r["rep"] not in slot or r["qps"] > slot[r["rep"]]["qps"]:
                slot[r["rep"]] = r

    def summary(slot):
        qs = sorted(x["qps"] for x in slot.values())
        med = statistics.median(qs)
        mid = min(slot.values(), key=lambda x: abs(x["qps"] - med))
        return {"qps": med, "lo": qs[0], "hi": qs[-1], "reps": len(qs), "p50": mid["p50_ms"], "p99": mid["p99_ms"],
                "note": mid.get("note", ""), "mode": mid["mode"]}

    out = []
    for ds in DATASETS.values():
        for f in FILTERS:
            for m in MODES:
                systems = {s: summary(slot) for (d, ff, mm, s), slot in best.items() if (d, ff, mm) == (ds, f, m) and slot}
                q = systems.pop("qenlo-vnni")
                py, avx2 = systems.pop("qenlo-py", None), systems.pop("qenlo-avx2", None)
                one_core = {s for s, v in systems.items() if m == "all" and v["mode"] == "1t" and s != "qdrant-grpc"}
                others = {s: v for s, v in systems.items()}
                pool = {s: {"qps": v["qps"], "lo": v["lo"], "hi": v["hi"], "one_core": s in one_core} for s, v in others.items()}
                rival = max(pool.items(), key=lambda kv: kv[1]["qps"])
                out.append({
                    "dataset": ds, "filter": f, "mode": m, "eligible": eligible[(ds, f)],
                    "qenlo": [q["lo"], q["hi"]], "qenlo_med": q["qps"], "qenlo_reps": q["reps"],
                    "qenlo_p50": q["p50"], "qenlo_p99": q["p99"],
                    "qenlo_py": [py["lo"], py["hi"]] if py else None, "qenlo_py_med": py["qps"] if py else None,
                    "qenlo_avx2": [avx2["lo"], avx2["hi"]] if avx2 else None,
                    "qenlo_avx2_med": avx2["qps"] if avx2 else None,
                    "others": others,
                    "pool": pool,
                    "rival": {"system": rival[0], "qps": rival[1]["qps"], "lo": rival[1]["lo"], "hi": rival[1]["hi"],
                              "one_core": rival[1]["one_core"]},
                    "lead": q["qps"] / rival[1]["qps"],
                    "lead_lo": q["lo"] / rival[1]["hi"],
                    "lead_hi": q["hi"] / rival[1]["lo"],
                })
    ing = {ds: {s: round(statistics.median(v), 2) for s, v in d.items()} for ds, d in ingest.items()}
    leads = sorted(c["lead"] for c in out)
    summary_ = {"run": RUN, "setups": len(out), "wins": sum(c["lead"] > 1 for c in out),
                "wins_every_repeat": sum(c["lead_lo"] > 1 for c in out), "min_lead": leads[0],
                "median_lead": statistics.median(leads), "max_lead": leads[-1]}
    OUT.mkdir(exist_ok=True)
    (OUT / "data.json").write_text(json.dumps({"cells": out, "ingest": ing, "summary": summary_}, indent=1))
    # The website's results table reads the same numbers.
    site = [{k: c[k] for k in ("dataset", "filter", "mode", "eligible", "qenlo", "qenlo_med", "qenlo_py", "qenlo_py_med", "rival", "lead")}
            | {"others": {s: round(v["qps"], 1) for s, v in c["pool"].items()},
               "one_core": [s for s, v in c["pool"].items() if v["one_core"]]} for c in out]
    (ROOT / "site/src/data/results.json").write_text(json.dumps({"cells": site, "summary": summary_}, indent=1))
    print(summary_)


if __name__ == "__main__":
    main()
