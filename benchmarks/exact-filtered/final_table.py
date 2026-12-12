"""Final exact-search table: Qenlo (run r7 by default, final code) vs every other system's best run.
Columns: single query on one thread; single query using all cores; throughput for 1000 queries on 4 threads.
Qenlo shows min-max over its repeat runs. Others were measured once each (usearch GloVe in r5, the rest in r4); a cell run in both takes the faster.
In the all-cores column a system's one-core result also counts, marked "(1 core)", the same rule as paper/benchmark/data.py."""
import os
import json, collections, sys
R = sys.argv[1] if len(sys.argv) > 1 else str(__import__("pathlib").Path(__file__).with_name("results.jsonl"))
rows = [json.loads(l) for l in open(R)]
def col(sys_, mode):
    if mode == "1t" and sys_ != "qdrant-grpc": return "single, 1 thread"
    if mode in ("auto",) or (sys_ == "qdrant-grpc" and mode == "1t"): return "single, all cores"
    return "throughput, 4 threads"
QENLO = {"qenlo-vnni": "Qenlo (Rust API)", "qenlo-py": "Qenlo (Python SDK)"}
best = collections.defaultdict(dict); qen = collections.defaultdict(lambda: collections.defaultdict(list))
rejected = []
for d in rows:
    # A row enters the table only at recall 1.0 with every reference distance matched.
    if d.get("recall", 0) < 1.0 or d.get("exact_frac", 0) < 1.0:
        rejected.append(d); continue
    key = (d["dataset"], d["scenario"], col(d["system"], d["mode"]))
    if d["system"] in QENLO:
        # Qenlo's throughput column is its batched API (search_batch); "tput" rows are 4 threads of single calls.
        if d["run"] == os.environ.get("QENLO_RUN", "r7") and d["mode"] != "tput": qen[key][QENLO[d["system"]]].append(d["qps"])
    elif d["system"] not in ("qenlo-avx2", "numpy") and d["run"] in ("r4", "r5"):
        if d["qps"] > best[key].get(d["system"], (0, ""))[0]: best[key][d["system"]] = (d["qps"], d["mode"])
def f(x): return f"{x:,.0f}"
for ds in ("nytimes-256", "glove-100"):
    print(f"\n### {ds}\n")
    print("| filter | eligible | mode | Qenlo (Rust API) | Qenlo (Python SDK) | best other | runner-up |")
    print("|---|---|---|---|---|---|---|")
    elig = {d["scenario"]: d["eligible"] for d in rows if d["dataset"] == ds}
    for sc in ("none", "ts50", "ts10", "ts1", "user0.1", "user+ts50"):
        for c in ("single, 1 thread", "single, all cores", "throughput, 4 threads"):
            k = (ds, sc, c); q = qen.get(k, {})
            fmt = lambda v: f"{f(min(v))}–{f(max(v))}" if v else "–"
            pool = {s: (v, s) for s, (v, m) in best.get(k, {}).items()}
            if c == "single, all cores":
                # A one-core result counts here too: an engine is free to use fewer cores than it is given.
                for s, (v, m) in best.get((ds, sc, "single, 1 thread"), {}).items():
                    if v > pool.get(s, (0, ""))[0]: pool[s] = (v, f"{s} (1 core)")
            o = sorted(((label, (v, label)) for v, label in pool.values()), key=lambda kv: -kv[1][0])
            oth = [f"{s} {f(v)}" for s, (v, m) in o[:2]] + ["–", "–"]
            print(f"| {sc} | {elig.get(sc,'')} | {c} | {fmt(q.get('Qenlo (Rust API)'))} | {fmt(q.get('Qenlo (Python SDK)'))} | {oth[0]} | {oth[1]} |")
if rejected:
    print(f"\n{len(rejected)} rows left out for recall or exact_frac below 1.0:", file=sys.stderr)
    for d in rejected:
        print(f"  {d['run']} {d['dataset']} {d['system']} {d['scenario']} {d['mode']}: recall {d.get('recall')} exact_frac {d.get('exact_frac')}", file=sys.stderr)
