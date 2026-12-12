import raw from "./exact.json"

export type Row = {
  dataset: "nytimes" | "glove"
  filter: string
  eligible: number
  mode: string
  qenlo: [number, number]
  py: [number, number] | null
  best: { name: string; qps: number }
  runner: { name: string; qps: number }
}

export type Setup = Row & {
  /** the fastest other engine we compare against (see `rival` below) */
  rival: { name: string; qps: number; oneThread: boolean }
  /** Qenlo's slower run divided by the rival */
  lead: number
}

export const ENGINE: Record<string, string> = {
  "numpy-1thread": "NumPy",
  "faiss-flat": "FAISS",
  "qdrant-grpc": "Qdrant",
  "qdrant-edge": "Qdrant Edge",
  "usearch-exact": "usearch",
  lancedb: "LanceDB",
  duckdb: "DuckDB",
  "sqlite-vec": "sqlite-vec",
}

export const DATASETS = [
  { id: "nytimes", label: "NYTimes", shape: "290k × 256" },
  { id: "glove", label: "GloVe", shape: "1.18M × 100" },
] as const

export const MODES = [
  { id: "single, 1 thread", label: "One query, one core" },
  { id: "single, all cores", label: "One query, all cores" },
  { id: "throughput, 4 threads", label: "Throughput, 4 cores" },
] as const

export const FILTERS = [
  { id: "none", label: "No filter" },
  { id: "ts50", label: "Last 50% by time" },
  { id: "ts10", label: "Last 10% by time" },
  { id: "ts1", label: "Last 1% by time" },
  { id: "user0.1", label: "One user (0.1%)" },
  { id: "user+ts50", label: "One user, half their history" },
] as const

const rows = raw as Row[]
const key = (r: { dataset: string; filter: string; mode: string }) => `${r.dataset}|${r.filter}|${r.mode}`
const byKey = new Map(rows.map((r) => [key(r), r]))

// In "all cores" mode an engine running on one core is also a fair rival, so
// the comparison takes whichever other engine was faster across both modes.
export const SETUPS: Setup[] = rows.map((r) => {
  let rival = { ...r.best, oneThread: false }
  if (r.mode === "single, all cores") {
    const one = byKey.get(key({ ...r, mode: "single, 1 thread" }))
    if (one && one.best.qps > rival.qps) rival = { ...one.best, oneThread: true }
  }
  return { ...r, rival, lead: r.qenlo[0] / rival.qps }
})

export const find = (dataset: string, mode: string, filter: string) =>
  SETUPS.find((s) => s.dataset === dataset && s.mode === mode && s.filter === filter)!

const leads = SETUPS.map((s) => s.lead).sort((a, b) => a - b)
export const MIN_LEAD = leads[0]
export const MEDIAN_LEAD = (leads[17] + leads[18]) / 2

export const fmt = (n: number) => n.toLocaleString("en-US")
export const fmtLead = (x: number) => (x >= 10 ? x.toFixed(0) : x.toFixed(1)) + "×"
