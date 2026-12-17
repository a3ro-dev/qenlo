<script setup lang="ts">
import { computed, ref } from "vue"
import results from "../data/results.json"

type Cell = {
  dataset: string
  filter: string
  mode: string
  eligible: number
  qenlo: [number, number]
  qenlo_med: number
  qenlo_py: [number, number] | number | null
  qenlo_py_med?: number | null
  rival: { system: string; qps: number; one_core: boolean }
  lead: number
  others: Record<string, number>
  one_core?: string[]
}
const cells = results.cells as unknown as Cell[]

const NAME: Record<string, string> = {
  "faiss-flat": "FAISS",
  "usearch-exact": "usearch",
  "qdrant-edge": "Qdrant Edge",
  "qdrant-grpc": "Qdrant (gRPC)",
  "numpy-1thread": "NumPy",
  lancedb: "LanceDB",
  "sqlite-vec": "sqlite-vec",
  duckdb: "DuckDB",
}
const SYSTEMS = Object.keys(NAME)

const DATASETS = [
  { id: "nytimes", label: "NYTimes", note: "290k vectors, 256 dims" },
  { id: "glove", label: "GloVe", note: "1.18M vectors, 100 dims" },
]
const MODES = [
  { id: "1t", label: "One core", note: "one query at a time on one core" },
  { id: "all", label: "All cores", note: "one query at a time, any number of cores" },
  { id: "tput", label: "Batched", note: "throughput on 4 cores with each system's batching" },
]
const FILTERS: Record<string, string> = {
  none: "No filter",
  ts50: "50% time window",
  ts10: "10% time window",
  ts1: "1% time window",
  "user0.1": "One user",
  "user+ts50": "One user, 50% window",
}

const ds = ref("nytimes")
const mode = ref("1t")
const every = ref(false)

const rows = computed(() => cells.filter((c) => c.dataset === ds.value && c.mode === mode.value))
const shown = computed(() => SYSTEMS.filter((s) => rows.value.some((r) => r.others[s] != null)))
const hasPy = computed(() => rows.value.some((r) => r.qenlo_py != null))
const modeNote = computed(() => MODES.find((m) => m.id === mode.value)!.note)

function qps(v: number) {
  if (v >= 1000) return Math.round(v).toLocaleString("en-US")
  if (v >= 100) return v.toFixed(0)
  return v.toFixed(1)
}
function range(r: [number, number]) {
  return `${qps(r[0])} to ${qps(r[1])}`
}
function py(v: Cell["qenlo_py"]) {
  if (v == null) return "·"
  return Array.isArray(v) ? range(v as [number, number]) : qps(v)
}
function rows_(n: number) {
  return n >= 1000 ? `${(n / 1000).toFixed(n >= 100000 ? 0 : 1)}k` : String(n)
}
function best(r: Cell) {
  let top = ""
  let v = -1
  for (const s of SYSTEMS) if ((r.others[s] ?? -1) > v) ((v = r.others[s]), (top = s))
  return top
}
</script>

<template>
  <div class="rt">
    <div class="rt-controls">
      <div class="chips" role="group" aria-label="Dataset">
        <button v-for="d in DATASETS" :key="d.id" :aria-pressed="ds === d.id" @click="ds = d.id">
          {{ d.label }} <span>{{ d.note }}</span>
        </button>
      </div>
      <div class="chips" role="group" aria-label="How queries were run">
        <button v-for="m in MODES" :key="m.id" :aria-pressed="mode === m.id" @click="mode = m.id">{{ m.label }}</button>
      </div>
    </div>

    <p class="rt-cap" id="rt-cap">
      Queries per second, higher is better, {{ modeNote }}. Each number is the median of three repeats. Qenlo also shows its
      slowest to fastest repeat, and the lead divides its median by the fastest other system's.
    </p>
    <div class="rt-scroll" :class="{ every }" tabindex="0" role="region" aria-labelledby="rt-cap">
      <table>
        <thead>
          <tr>
            <th scope="col" class="sticky">Filter</th>
            <th scope="col" class="num rows">Rows searched</th>
            <th scope="col" class="num q">Qenlo</th>
            <th v-if="hasPy" scope="col" class="num">Qenlo via Python</th>
            <template v-if="every">
              <th v-for="s in shown" :key="s" scope="col" class="num">{{ NAME[s] }}</th>
            </template>
            <template v-else>
              <th scope="col">Next fastest</th>
              <th scope="col" class="num speed">Its speed</th>
            </template>
            <th scope="col" class="num">Lead</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in rows" :key="r.filter">
            <th scope="row" class="sticky">{{ FILTERS[r.filter] }}</th>
            <td class="num dim rows">{{ rows_(r.eligible) }}</td>
            <td class="num q">{{ qps(r.qenlo_med) }}<span class="hi"> ({{ qps(r.qenlo[0]) }} to {{ qps(r.qenlo[1]) }})</span></td>
            <td v-if="hasPy" class="num">{{ r.qenlo_py_med != null ? qps(r.qenlo_py_med) : "·" }}<span v-if="r.qenlo_py_med != null" class="hi"> ({{ py(r.qenlo_py) }})</span></td>
            <template v-if="every">
              <td v-for="s in shown" :key="s" class="num" :class="{ best: s === best(r) }">
                {{ r.others[s] != null ? qps(r.others[s]) : "·" }}<sup v-if="r.one_core?.includes(s)" title="From its one-core run">1</sup>
              </td>
            </template>
            <template v-else>
              <td>
                {{ NAME[r.rival.system] }}<sup v-if="r.rival.one_core && mode === 'all'" title="Its best speed came from the one-core run">1</sup>
                <span class="inline-speed">{{ qps(r.rival.qps) }}</span>
              </td>
              <td class="num speed">{{ qps(r.rival.qps) }}</td>
            </template>
            <td class="num lead">{{ r.lead.toFixed(1) }}×</td>
          </tr>
        </tbody>
      </table>
    </div>
    <div class="rt-foot">
      <button class="linkish" :aria-pressed="every" @click="every = !every">
        {{ every ? "Show only the fastest other system" : "Show every system" }}
      </button>
      <p v-if="mode === 'all'">
        <sup>1</sup> In this mode each system is taken at its best, so a one-core run counts when it was faster.
      </p>
      <p v-if="every">The underlined number is the fastest other system in that row. A dot means the system was not run there.</p>
    </div>
  </div>
</template>

<style scoped>
.rt-controls { display: flex; flex-wrap: wrap; gap: 10px 18px; margin-bottom: 14px; }
.chips { display: flex; flex-wrap: wrap; gap: 6px; }
.chips button {
  font: inherit; font-size: 13px; color: var(--muted); background: transparent; border: 1px solid var(--line);
  border-radius: 999px; padding: 7px 14px; cursor: pointer;
}
.chips button span { color: #6f7277; margin-left: 4px; }
.chips button[aria-pressed="true"] { color: var(--text); background: #1f2226; border-color: #3a3e44; }
.chips button[aria-pressed="true"] span { color: var(--muted); }
.rt-scroll { overflow-x: auto; border: 1px solid var(--line); border-radius: 14px; background: var(--panel); }
table { border-collapse: collapse; width: 100%; min-width: 640px; font-size: 14px; }
.rt-cap { color: var(--muted); font-size: 13.5px; margin: 0 0 10px; max-width: 80ch; }
.inline-speed { display: none; }
th, td { padding: 10px 16px; text-align: left; white-space: nowrap; border-top: 1px solid var(--line); }
thead th { font-weight: 500; color: var(--muted); font-size: 12.5px; border-top: 0; padding-top: 14px; }
tbody th { font-weight: 500; }
.num { text-align: right; font-family: var(--mono); font-variant-numeric: tabular-nums; font-size: 13.5px; }
thead .num { font-family: var(--sans); font-size: 12.5px; }
.q { color: #8fc2f5; }
thead .q { color: #8fc2f5; }
.dim { color: var(--muted); }
.lead { color: var(--text); font-weight: 600; }
.best { text-decoration: underline; text-decoration-color: var(--orange); text-underline-offset: 4px; }
.sticky { position: sticky; left: 0; background: var(--panel); z-index: 1; }
sup { color: var(--orange); font-size: 10px; margin-left: 2px; }
.rt-foot { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px 18px; margin-top: 10px; }
.rt-foot p { margin: 0; color: var(--muted); font-size: 13px; }
.linkish {
  font: inherit; font-size: 13px; color: var(--text); background: none; border: 0; padding: 0; cursor: pointer;
  text-decoration: underline; text-decoration-color: #555a61; text-underline-offset: 3px;
}
.linkish:hover { color: var(--orange); }
@media (max-width: 620px) {
  .chips button span { display: none; }
  th, td { padding: 9px 10px; }
  .rt-scroll:not(.every) table { min-width: 0; }
  .rt-scroll:not(.every) .rows, .rt-scroll:not(.every) .speed { display: none; }
  .rt-scroll:not(.every) .inline-speed { display: block; font-family: var(--mono); font-size: 12px; color: var(--muted); }
  tbody th { white-space: normal; min-width: 6.5em; }
  .num { font-size: 12.5px; }
  .rt-scroll:not(.every) .hi { display: block; font-size: 11.5px; color: #6f9cc9; }
}
</style>
