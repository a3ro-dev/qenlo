#!/bin/bash
set -euo pipefail
# run_r8.sh <raw root> <workload root> [repeats]: every system on both datasets in one session, REPEATS times.
# Each repeat runs the datasets and systems in a rotated order so no system always runs first or last.
# Needs a Qdrant 1.20.3 server binary in $QDRANT_BIN (started and stopped here, around qdrant-grpc only).
RAWR=$1; WLR=$2; REPS=${3:-5}; HERE=$(cd "$(dirname "$0")" && pwd)
export RUN=${RUN:-r8} MODES=${MODES:-1t,auto,tput,batch}
SYS=(qenlo qenlo-avx2 qenlo-py faiss-flat usearch-exact numpy-1t qdrant-edge qdrant-grpc lancedb sqlite-vec duckdb)
DSS=("nytimes-256-angular nytimes-256" "glove-100-angular glove-100")
for rep in $(seq 1 "$REPS"); do
  export REP=$rep
  n=${#SYS[@]}; k=$(( (rep - 1) % n )); ORDER=("${SYS[@]:k}" "${SYS[@]:0:k}")
  for j in 0 1; do
    d=${DSS[$(( (j + rep) % 2 ))]}; src=${d% *}; label=${d#* }
    for s in "${ORDER[@]}"; do
      if [ "$s" = qdrant-grpc ]; then
        store=$(mktemp -d)
        (cd "$store" && QDRANT__STORAGE__STORAGE_PATH=$store/storage QDRANT__TELEMETRY_DISABLED=true exec "$QDRANT_BIN" > "$store/log" 2>&1) &
        qpid=$!
        for _ in $(seq 60); do curl -s -o /dev/null --noproxy 127.0.0.1 http://127.0.0.1:6333/readyz && break; sleep 1; done
      fi
      SYSTEMS=$s bash "$HERE/run_exact.sh" "$RAWR/$src" "$WLR/$src" "$label" > /dev/null || echo "FAILED $s $label rep $rep" >&2
      if [ "$s" = qdrant-grpc ]; then kill "$qpid"; wait "$qpid" || true; rm -rf "$store"; fi
    done
  done
done
