"""Convert an ANN-Benchmarks HDF5 file to the raw layout exact_prep.py reads, dropping zero-norm rows.
usage: h5raw.py <dataset.hdf5> <out dir> <name>"""
import sys, json, pathlib, h5py, numpy as np
src, out, name = sys.argv[1], pathlib.Path(sys.argv[2]), sys.argv[3]
out.mkdir(parents=True, exist_ok=True)
with h5py.File(src, "r") as f:
    X = np.asarray(f["train"], dtype=np.float32); Q = np.asarray(f["test"], dtype=np.float32)
X = X[np.linalg.norm(X, axis=1) > 0]; Q = Q[np.linalg.norm(Q, axis=1) > 0]  # cosine is undefined for zero vectors
X.tofile(out / "base.f32"); Q.tofile(out / "query.f32")
json.dump({"dim": int(X.shape[1]), "n": int(len(X)), "source": f"ann-benchmarks {name}"}, open(out / "meta.json", "w"))
print(name, X.shape, Q.shape)
