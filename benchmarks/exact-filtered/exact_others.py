"""Exact (brute-force) filtered search with other embedded engines on the shared workload.
usage: exact_others.py <raw dir> <workload dir> <system> [max queries per scenario]
Modes: 1t = one query at a time on one thread; tput = the engine's own best way to run all queries
with 4 threads (FAISS: one batched call, which uses BLAS). Filters are the same predicates as Qenlo's.
Ground truth and scoring are identical to exact_bench.rs.
Every system gets the same treatment (run r8 on): WARM untimed warm-up queries (default 20) before each
timed (scenario, mode), and every timed loop repeats the query set until at least MIN_S seconds
(default 1.0) have passed, so fast filters are not timed over a few milliseconds. Recall is scored
on the first pass."""
import json, sys, time, pathlib, os, tempfile, numpy as np
raw, wl, system = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
maxq = int(sys.argv[4]) if len(sys.argv) > 4 else 10**9
W = json.load(open(wl / "workload.json")); N, dim = W["n"], W["dim"]
X = np.fromfile(raw / "base.f32", dtype=np.float32).reshape(-1, dim)
Q = np.fromfile(wl / "query.f32", dtype=np.float32).reshape(-1, dim)[:maxq]
ts = np.fromfile(wl / "ts.i64", dtype=np.int64); user = np.fromfile(wl / "user.i64", dtype=np.int64)
nq = len(Q)
Xn = X / np.linalg.norm(X, axis=1, keepdims=True); Qn = Q / np.linalg.norm(Q, axis=1, keepdims=True)

def score(name, eligible, ids, dists):
    gt = np.fromfile(wl / f"gt_{name}.i32", dtype=np.int32).reshape(-1, 10)[:nq]
    gd = np.fromfile(wl / f"gd_{name}.f64", dtype=np.float64).reshape(-1, 10)[:nq]
    kk = min(10, eligible); hits = exact = 0
    m = mask_of(next(s for s in W["scenarios"] if s["name"] == name))
    for i in range(nq):
        # Tie-aware recall (ann-benchmarks style): a returned row counts when its true FP64
        # distance, recomputed from the raw vectors, is within 1e-6 of the k-th true distance.
        # Only rows that satisfy the scenario's filter count, each once, so a broken filter
        # cannot score wrong-user or out-of-range rows that happen to sit at the right distance.
        ret = [int(x) for x in ids[i][:kk]]
        seen = set(); ok = []
        for x in ret:
            ok.append(0 <= x < N and bool(m[x]) and x not in seen); seen.add(x)
        got = np.asarray([x for x, v in zip(ret, ok) if v], dtype=np.int64)
        if len(got):
            q64 = Q[i].astype(np.float64); r64 = X[got].astype(np.float64)
            true_d = 1 - (r64 @ q64) / (np.linalg.norm(r64, axis=1) * np.linalg.norm(q64))
            hits += int((true_d <= gd[i][kk - 1] + 1e-6).sum())
        d = np.asarray(dists[i][:kk], dtype=np.float64)
        exact += int(len(d) == kk and all(ok) and np.all(np.abs(d - gd[i][:kk]) < 1e-5))
    return hits / (nq * kk), exact / nq

WARM = int(os.environ.get("WARM", "20")); MIN_S = float(os.environ.get("MIN_S", "1.0"))

def timed(call, qs):
    """Single queries: call(q) -> (ids, dists). Returns qps, latencies (ms), ids and dists of the first pass."""
    for q in qs[:WARM]: call(q)
    lat, I, D, done = [], [], [], 0
    T = time.perf_counter()
    while True:
        for q in qs:
            t0 = time.perf_counter(); i, d = call(q); lat.append((time.perf_counter() - t0) * 1e3)
            if done < len(qs): I.append(i); D.append(d)
            done += 1
        if time.perf_counter() - T >= MIN_S: break
    return done / (time.perf_counter() - T), lat, I, D

def timed_all(run):
    """Whole query set in one go: run() -> (ids, dists) for every query. Repeated until MIN_S."""
    run_warm = WARM > 0
    if run_warm: run()
    first, done = None, 0
    T = time.perf_counter()
    while True:
        out = run(); done += nq
        if first is None: first = out
        if time.perf_counter() - T >= MIN_S: break
    return done / (time.perf_counter() - T), first[0], first[1]

def emit(name, eligible, mode, qps, lat, rec, ex, ingest, note=""):
    lat = sorted(lat)
    p = lambda f: lat[min(int(len(lat) * f), len(lat) - 1)] if lat else -1
    print(json.dumps({"system": system, "scenario": name, "eligible": eligible, "mode": mode, "qps": round(qps, 1),
                      "p50_ms": round(p(0.5), 3), "p99_ms": round(p(0.99), 3), "recall": round(rec, 4),
                      "exact_frac": round(ex, 4), "ingest_s": round(ingest, 2), "nq": nq, "note": note}), flush=True)

def mask_of(s):
    m = (ts >= s["ts_lo"]) & (ts < s["ts_hi"])
    if s["user"] >= 0: m &= user == s["user"]
    return m

if system == "faiss-flat":
    import faiss
    t = time.perf_counter(); idx = faiss.IndexFlatIP(dim); idx.add(Xn); ingest = time.perf_counter() - t
    for s in W["scenarios"]:
        m = mask_of(s)
        sel = None if s["name"] == "none" else faiss.IDSelectorBitmap(np.packbits(m, bitorder="little"))
        params = faiss.SearchParameters(sel=sel) if sel is not None else None
        def one(q):
            d, i = idx.search(q[None], 10, params=params); return i[0], 1 - d[0]
        for label, th, note in (("1t", 1, "one thread"), ("auto", 4, "one query at a time, 4 OpenMP threads")):
            faiss.omp_set_num_threads(th)
            qps, lat, I, D = timed(one, Qn)
            r, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], label, qps, lat, r, e, ingest, note + "; bitmap selector built once per scenario (not timed)")
        faiss.omp_set_num_threads(4)
        def allq():
            d, i = idx.search(Qn, 10, params=params); return i, 1 - d
        qps, I, D = timed_all(allq)
        r, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "tput", qps, [], r, e, ingest, "one batched call, 4 OpenMP threads")
elif system == "numpy":
    ingest = 0.0
    for s in W["scenarios"]:
        m = mask_of(s)
        def one(q):
            idxs = np.nonzero(m)[0]; sims = Xn[idxs] @ q if s["name"] != "none" else Xn @ q
            top = np.argpartition(-sims, 10)[:10] if len(sims) > 10 else np.arange(len(sims)); top = top[np.argsort(-sims[top])]
            return (idxs[top] if s["name"] != "none" else top), 1 - sims[top]
        qps, lat, I, D = timed(one, Qn)
        r, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "1t", qps, lat, r, e, ingest, "numpy fancy-index + matvec, OpenBLAS threads default")
elif system == "usearch-exact":
    from usearch.index import search as usearch_search, MetricKind
    ingest = 0.0
    for s in W["scenarios"]:
        # usearch's Python exact search takes no filter, so a filtered scenario copies the eligible
        # rows out first (copy time reported in the note, not in QPS) and maps keys back.
        if s["name"] == "none":
            base, keymap, note = Xn, None, "no filter"
        else:
            t0 = time.perf_counter(); keymap = np.flatnonzero(mask_of(s)); base = np.ascontiguousarray(Xn[keymap])
            note = f"eligible rows copied out first: {(time.perf_counter() - t0) * 1e3:.1f} ms, not in QPS"
        fix = (lambda k: k) if keymap is None else (lambda k: keymap[np.asarray(k, dtype=np.int64)])
        def one(q):
            m = usearch_search(base, q, min(10, len(base)), MetricKind.Cos, exact=True, threads=1); return fix(m.keys), m.distances
        qps, lat, I, D = timed(one, Qn)
        r, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "1t", qps, lat, r, e, ingest, note)
        # Batches of 100 queries: one call with every query allocates a full distance matrix and
        # runs out of memory on 1.18M rows.
        def allq():
            keys, dists = [], []
            for b in range(0, nq, 100):
                m = usearch_search(base, Qn[b:b+100], min(10, len(base)), MetricKind.Cos, exact=True, threads=4)
                keys += [fix(k) for k in m.keys]; dists += list(m.distances)
            return keys, dists
        qps, keys, dists = timed_all(allq)
        r, e = score(s["name"], s["eligible"], keys, dists); emit(s["name"], s["eligible"], "tput", qps, [], r, e, ingest, "batches of 100 queries, 4 threads; " + note)
elif system == "qenlo-py":
    # Qenlo through its own Python SDK (ctypes over qenlo-ffi), so it pays a Python call per query
    # like every other system here. Same build as the Rust rows; one search() call per query.
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "sdk" / "python" / "src"))
    from qenlo import Collection, Filter
    t = time.perf_counter(); col = Collection.memory(dimension=dim, max_load_bytes=8 << 30)  # 512 MiB default admits ~600k rows at d=100
    for b in range(0, N, 100000):
        e = min(N, b + 100000)
        col.add_buffer(np.ascontiguousarray(X[b:e]), list(range(b, e)), user_ids=[int(u) for u in user[b:e]], timestamps=[int(x) for x in ts[b:e]])
    ingest = time.perf_counter() - t
    for s in W["scenarios"]:
        f = Filter(user_id=None if s["user"] < 0 else int(s["user"]), timestamp_lower=int(s["ts_lo"]), timestamp_upper=int(s["ts_hi"]))
        last = {}
        def one(q):
            r = col.search(q, f, 10); last["r"] = r
            return [x.id for x in r.results], [x.distance for x in r.results]
        qps, lat, I, D = timed(one, Q)
        rep = last["r"].report
        rr, e = score(s["name"], s["eligible"], I, D)
        emit(s["name"], s["eligible"], "auto", qps, lat, rr, e, ingest, f"python SDK, one call per query; engine reports {rep.algorithm} / {rep.actual_backend}")
elif system == "lancedb":
    import lancedb, pyarrow as pa
    d = tempfile.mkdtemp(); db = lancedb.connect(d)
    t = time.perf_counter()
    tbl = db.create_table("t", pa.table({"id": np.arange(N), "user": user, "ts": ts,
                                         "vector": pa.FixedSizeListArray.from_arrays(pa.array(X.reshape(-1)), dim)}))
    ingest = time.perf_counter() - t
    for s in W["scenarios"]:
        where = None if s["name"] == "none" else (f"ts >= {s['ts_lo']} AND ts < {s['ts_hi']}" + (f" AND user = {s['user']}" if s["user"] >= 0 else ""))
        def one(q):
            qb = tbl.search(q).distance_type("cosine").limit(10).select(["id"])
            if where: qb = qb.where(where, prefilter=True)
            r = qb.to_arrow(); return r["id"].to_numpy(), r["_distance"].to_numpy()
        qps, lat, I, D = timed(one, Q)
        rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "1t", qps, lat, rr, e, ingest, "no vector index (brute force), prefilter, default threads")
elif system == "sqlite-vec":
    import sqlite3, sqlite_vec
    con = sqlite3.connect(":memory:"); con.enable_load_extension(True); sqlite_vec.load(con)
    t = time.perf_counter()
    con.execute(f"create virtual table v using vec0(id integer primary key, embedding float[{dim}] distance_metric=cosine, user integer, ts integer)")
    con.executemany("insert into v(id, embedding, user, ts) values (?,?,?,?)", ((i, X[i].tobytes(), int(user[i]), int(ts[i])) for i in range(N)))
    ingest = time.perf_counter() - t
    for s in W["scenarios"]:
        cond = "" if s["name"] == "none" else (f" and ts >= {s['ts_lo']} and ts < {s['ts_hi']}" + (f" and user = {s['user']}" if s["user"] >= 0 else ""))
        sql = f"select id, distance from v where embedding match ? and k = 10{cond}"
        def one(q):
            rows = con.execute(sql, (q.tobytes(),)).fetchall(); return [r[0] for r in rows], [r[1] for r in rows]
        qps, lat, I, D = timed(one, Q)
        rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "1t", qps, lat, rr, e, ingest, "vec0 with metadata columns")
elif system == "duckdb":
    import duckdb, pyarrow as pa
    con = duckdb.connect(); con.execute("set threads=1")
    t = time.perf_counter()
    arrow_rows = pa.table({"id": np.arange(N), "user": user, "ts": ts, "v": pa.FixedSizeListArray.from_arrays(pa.array(Xn.reshape(-1)), dim)})
    con.execute("create table t as select * from arrow_rows"); ingest = time.perf_counter() - t
    for s in W["scenarios"]:
        cond = "" if s["name"] == "none" else (f"where ts >= {s['ts_lo']} and ts < {s['ts_hi']}" + (f" and user = {s['user']}" if s["user"] >= 0 else ""))
        sql = f"select id, array_cosine_distance(v, ?::FLOAT[{dim}]) d from t {cond} order by d limit 10"
        def one(q):
            rows = con.execute(sql, [q.tolist()]).fetchall(); return [r[0] for r in rows], [r[1] for r in rows]
        qps, lat, I, D = timed(one, Qn)
        rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "1t", qps, lat, rr, e, ingest, "SQL brute force, 1 thread")
elif system == "qdrant-grpc":
    from qdrant_client import QdrantClient, models as qm
    c = QdrantClient(host="127.0.0.1", grpc_port=6334, prefer_grpc=True, timeout=600)
    name = "bench"
    if c.collection_exists(name): c.delete_collection(name)
    t = time.perf_counter()
    # Plain (no HNSW) storage: exact=True scans every eligible point; indexing is disabled so no
    # background optimizer competes for CPU during the timed queries.
    c.create_collection(name, vectors_config=qm.VectorParams(size=dim, distance=qm.Distance.COSINE),
                        optimizers_config=qm.OptimizersConfigDiff(indexing_threshold=0))
    c.create_payload_index(name, "user", qm.PayloadSchemaType.INTEGER)
    c.create_payload_index(name, "ts", qm.PayloadSchemaType.INTEGER)
    c.upload_collection(name, vectors=X, payload=[{"user": int(user[i]), "ts": int(ts[i])} for i in range(N)],
                        ids=list(range(N)), batch_size=1024, parallel=1, wait=True)
    while c.get_collection(name).status != qm.CollectionStatus.GREEN: time.sleep(0.5)
    ingest = time.perf_counter() - t
    sp = qm.SearchParams(exact=True)
    def flt(s):
        if s["name"] == "none": return None
        must = [qm.FieldCondition(key="ts", range=qm.Range(gte=s["ts_lo"], lt=s["ts_hi"]))]
        if s["user"] >= 0: must.append(qm.FieldCondition(key="user", match=qm.MatchValue(value=s["user"])))
        return qm.Filter(must=must)
    for s in W["scenarios"]:
        f = flt(s)
        def one(q):
            r = c.query_points(name, query=q.tolist(), limit=10, search_params=sp, query_filter=f, with_payload=False).points
            return [p.id for p in r], [1 - p.score for p in r]
        qps, lat, I, D = timed(one, Q)
        rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "1t", qps, lat, rr, e, ingest, "gRPC, one request at a time; server uses its own threads")
        def allq():
            I, D = [], []
            for b in range(0, nq, 64):
                reqs = [qm.QueryRequest(query=q.tolist(), limit=10, params=sp, filter=f, with_payload=False) for q in Q[b:b+64]]
                for res in c.query_batch_points(name, reqs):
                    I.append([p.id for p in res.points]); D.append([1 - p.score for p in res.points])
            return I, D
        qps, I, D = timed_all(allq)
        rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "tput", qps, [], rr, e, ingest, "gRPC batch of 64 queries per request")
elif system == "qdrant-edge":
    # Qdrant Edge (qdrant-edge-py): Qdrant's in-process engine, no server. Tuned per Qdrant's docs
    # for exact filtered search: payload kept in RAM, integer payload indexes on both filter
    # fields, HNSW building disabled (exact=True never uses it), segments merged by optimize() into 4 (one per CPU, so one query can use every core),
    # no payload or vectors returned.
    import qdrant_edge as qe, shutil
    d = tempfile.mkdtemp()
    def config(threads):
        return qe.EdgeConfig(vectors=qe.EdgeVectorParams(size=dim, distance=qe.Distance.Cosine),
                             on_disk_payload=False, max_search_threads=threads,
                             optimizers=qe.EdgeOptimizersConfig(indexing_threshold=0, default_segment_number=4))
    t = time.perf_counter()
    shard = qe.EdgeShard.create(d, config(None))
    shard.update(qe.UpdateOperation.create_field_index("user", qe.PayloadSchemaType.Integer))
    shard.update(qe.UpdateOperation.create_field_index("ts", qe.PayloadSchemaType.Integer))
    for b in range(0, N, 4096):
        pts = [qe.Point(i, X[i].tolist(), {"user": int(user[i]), "ts": int(ts[i])}) for i in range(b, min(b + 4096, N))]
        shard.update(qe.UpdateOperation.upsert_points(pts))
    shard.optimize(); shard.flush()
    ingest = time.perf_counter() - t
    sp = qe.SearchParams(exact=True)
    def flt(s):
        if s["name"] == "none": return None
        must = [qe.FieldCondition(key="ts", range=qe.RangeFloat(gte=float(s["ts_lo"]), lt=float(s["ts_hi"])))]
        if s["user"] >= 0: must.append(qe.FieldCondition(key="user", match=qe.MatchValue(value=int(s["user"]))))
        return qe.Filter(must=must)
    def req(q, f):
        return qe.QueryRequest(limit=10, query=qe.Query.Nearest(q.tolist()), filter=f, params=sp,
                               with_payload=False, with_vector=False)
    def run(label, note):
        for s in W["scenarios"]:
            f = flt(s)
            def one(q):
                r = shard.query(req(q, f)); return [p.id for p in r], [1 - p.score for p in r]
            qps, lat, I, D = timed(one, Q)
            rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], label, qps, lat, rr, e, ingest, note)
            if label == "auto":
                def allq():
                    I, D = [], []
                    for b in range(0, nq, 64):
                        for res in shard.query_batch(qe.QueryBatchRequest([req(q, f) for q in Q[b:b+64]])):
                            I.append([p.id for p in res]); D.append([1 - p.score for p in res])
                    return I, D
                qps, I, D = timed_all(allq)
                rr, e = score(s["name"], s["eligible"], I, D); emit(s["name"], s["eligible"], "batch", qps, [], rr, e, ingest, "query_batch of 64, default search threads")
    run("auto", "in-process, default search threads (one per CPU), one query at a time")
    shard.close()
    shard = qe.EdgeShard.load(d, config(1))
    run("1t", "in-process, max_search_threads=1, one query at a time")
    shard.close(); shutil.rmtree(d, ignore_errors=True)
else:
    raise SystemExit("unknown system " + system)
