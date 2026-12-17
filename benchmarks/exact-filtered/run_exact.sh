#!/bin/bash
set -euo pipefail
# run_exact.sh <raw dataset dir> <workload dir> <label>; appends JSON rows to $OUT (default ./results.jsonl). RUN (the run label) is required. SYSTEMS, NQ_FAST, NQ_SLOW, VENV, HOST_LABEL, REP (repeat number), MODES (Qenlo modes), WARM and MIN_S are optional env vars.
RAW=$1; WL=$2; DS=$3; : "${RUN:?set RUN to a run label such as r8}"; HERE=$(cd "$(dirname "$0")" && pwd); OUT=${OUT:-$HERE/results.jsonl}
mkdir -p $(dirname $OUT); [ -n "${VENV:-}" ] && source "$VENV/bin/activate"
tag() { python3 -c "import sys,json,socket
for l in sys.stdin:
  l=l.strip()
  if l.startswith('{'):
    d=json.loads(l); d.update(dataset='$DS', run='$RUN', rep=int('${REP:-0}'), host='${HOST_LABEL:-4vCPU Xeon 2.1GHz AVX-512, 15GB}'); print(json.dumps(d), flush=True)
  else: print(l, file=sys.stderr)" | tee -a $OUT; }
BIN=$HERE/../../target/release/examples/exact_bench
for sys in ${SYSTEMS:-qenlo qenlo-avx2 faiss-flat usearch-exact numpy-1t lancedb sqlite-vec duckdb qdrant-grpc qdrant-edge}; do
  case $sys in
    qenlo) $BIN $RAW $WL qenlo-vnni | tag ;;
    qenlo-avx2) QENLO_NO_AVX512=1 $BIN $RAW $WL qenlo-avx2 | tag ;;
    numpy-1t) OPENBLAS_NUM_THREADS=1 python3 $HERE/exact_others.py $RAW $WL numpy ${NQ_FAST:-10000} | sed "s/\"system\": \"numpy\"/\"system\": \"numpy-1thread\"/" | tag ;;
    faiss-flat|usearch-exact|numpy|qdrant-edge|qdrant-grpc|qenlo-py) python3 $HERE/exact_others.py $RAW $WL $sys ${NQ_FAST:-10000} | tag ;;
    *) python3 $HERE/exact_others.py $RAW $WL $sys ${NQ_SLOW:-200} | tag ;;
  esac
done
