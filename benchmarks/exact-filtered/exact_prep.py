"""Shared exact-search workload: metadata, filter scenarios, fp64 ground truth.
usage: exact_prep.py <raw dir> <out dir> <nq>
Rows get user_id = i % 1000 and timestamp = a fixed random permutation of 0..N-1.
Vectors are compared by cosine (Qenlo normalises on insert), so ground truth uses unit vectors."""
import json, sys, pathlib, numpy as np
src, out, nq = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), int(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)
meta = json.load(open(src / "meta.json")); dim = meta["dim"]
X = np.fromfile(src / "base.f32", dtype=np.float32).reshape(-1, dim)
Q = np.fromfile(src / "query.f32", dtype=np.float32).reshape(-1, dim)[:nq]
N, nq = len(X), len(Q)
rng = np.random.default_rng(42)
ts = rng.permutation(N).astype(np.int64)
user = (np.arange(N) % 1000).astype(np.int64)
ts.tofile(out / "ts.i64"); user.tofile(out / "user.i64")
# Normalise in FP64 so the oracle is the raw-vector FP64 cosine that both scorers recompute.
X64, Q64 = X.astype(np.float64), Q.astype(np.float64)
Xn = X64 / np.linalg.norm(X64, axis=1, keepdims=True)
Qn = Q64 / np.linalg.norm(Q64, axis=1, keepdims=True)
Q.tofile(out / "query.f32")
# scenarios: name, user (or -1), ts_lo, ts_hi (exclusive)
S = [("none", -1, 0, N), ("ts50", -1, 0, N // 2), ("ts10", -1, 0, N // 10), ("ts1", -1, 0, N // 100),
     ("user0.1", 7, 0, N), ("user+ts50", 7, 0, N // 2)]
scen = []
for name, u, lo, hi in S:
    mask = (ts >= lo) & (ts < hi)
    if u >= 0: mask &= user == u
    idx = np.nonzero(mask)[0]
    if len(idx) == 0: sys.exit(f"scenario {name} selects no rows")
    # Truth files are always 10 wide; with fewer eligible rows the tail is id -1 and distance NaN,
    # and both scorers read only the first min(10, eligible) entries.
    kk = min(10, len(idx))
    gt = np.full((nq, 10), -1, np.int32); gd = np.full((nq, 10), np.nan, np.float64)
    for b in range(0, nq, 100):
        sims = Qn[b:b + 100] @ Xn[idx].T
        top = np.argpartition(-sims, 10, axis=1)[:, :10] if len(idx) > 10 else np.tile(np.arange(len(idx)), (len(sims), 1))
        for r in range(len(sims)):
            o = top[r][np.argsort(-sims[r, top[r]], kind="stable")]
            gt[b + r, :kk] = idx[o]; gd[b + r, :kk] = 1.0 - sims[r, o]
    gt.tofile(out / f"gt_{name}.i32"); gd.tofile(out / f"gd_{name}.f64")
    scen.append({"name": name, "user": u, "ts_lo": lo, "ts_hi": hi, "eligible": int(len(idx))})
    print(name, len(idx), flush=True)
json.dump({"n": N, "dim": dim, "nq": nq, "source": meta["source"], "scenarios": scen}, open(out / "workload.json", "w"), indent=1)
