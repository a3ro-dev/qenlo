import statistics, subprocess, time
from pathlib import Path

import numpy as np
from qenlo import Collection, Filter

DATA = Path(__file__).resolve().parent.parent / "data/ag-news/ag-news-100k-384.f32"
N, DIM = 100_000, 384


def say(s=""):
    print(s, flush=True)


def pause(s):  # readability only; never inside a timed region
    time.sleep(s * 2)


say("== 1. load ==")
gpu = subprocess.run(["nvidia-smi", "--query-gpu=name", "--format=csv,noheader"], capture_output=True, text=True, creationflags=0x08000000).stdout.strip()
say(f"gpu: {gpu}")
t0 = time.perf_counter()
raw = np.fromfile(DATA, dtype="<f4").reshape(-1, DIM)
read_s = time.perf_counter() - t0
vecs, query = np.ascontiguousarray(raw[:N]), raw[101_000]  # query is outside the corpus
say(f"read {vecs.nbytes / 1e6:.1f} MB from disk in {read_s:.3f} s  ({N:,} x {DIM} float32)")
pause(2)

ids = np.arange(N, dtype=np.uint64)
user_ids, stamps = (ids % 8).tolist(), ids.astype(np.int64).tolist()  # synthetic metadata
db = Collection.memory(dimension=DIM, backend="gpu-required")
t0 = time.perf_counter()
db.add_buffer(vecs, ids.tolist(), user_ids=user_ids, timestamps=stamps)
ing = time.perf_counter() - t0
st = db.stats()
say(f"ingested {st.live_rows:,} rows in {ing:.3f} s  ({N / ing / 1e3:.0f}k rows/s)")
say("metadata is synthetic: user_id = row % 8, timestamp = row")
pause(4)

say("\n== 2. filtered exact search, top-10 ==")
flt = Filter(user_id=3, timestamp_lower=20_000, timestamp_upper=60_000)
say("filter: user_id == 3 and 20000 <= timestamp < 60000")
pause(2)
q = query.tolist()
db.search(q, flt, 10)  # warm-up
ms = []
for _ in range(200):
    t0 = time.perf_counter()
    resp = db.search(q, flt, 10)
    ms.append((time.perf_counter() - t0) * 1e3)
ms.sort()
rep = resp.report
say(f"backend={rep.actual_backend} algorithm={rep.algorithm} filter={rep.filter_execution}")
say(f"latency over {len(ms)} runs: p50 {statistics.median(ms):.2f} ms  p95 {ms[189]:.2f} ms  max {ms[-1]:.2f} ms")
kept0 = int(((ids % 8 == 3) & (ids >= 20_000) & (ids < 60_000)).sum())
say(f"rows kept by filter: {kept0:,} of {N:,}")
say("rank  id      distance")
for i, r in enumerate(resp.results, 1):
    say(f"{i:>4}  {r.id:<6}  {r.distance:.4f}")
pause(5)

say("\n== 3. same query, different filters ==")
say("filter                            rows kept   p50 ms")
cases = [("user 3, ts 20k-60k", flt), ("user 3, ts 20k-22k", Filter(3, 20_000, 22_000)),
         ("user 3 only", Filter(user_id=3)), ("ts 0-50k only", Filter(timestamp_lower=0, timestamp_upper=50_000)),
         ("no filter", Filter())]
for name, f in cases:
    m = np.ones(N, bool)
    if f.user_id is not None:
        m &= ids % 8 == f.user_id
    if f.timestamp_lower is not None:
        m &= ids >= f.timestamp_lower
    if f.timestamp_upper is not None:
        m &= ids < f.timestamp_upper
    kept = int(m.sum())
    for _ in range(5):
        db.search(q, f, 10)
    t = []
    for _ in range(50):
        t0 = time.perf_counter()
        r = db.search(q, f, 10)
        t.append((time.perf_counter() - t0) * 1e3)
    say(f"{name:<32}  {kept:>9,}  {statistics.median(t):>7.2f}")
    pause(1.5)
db.close()
pause(4)
