<script setup lang="ts">
import { computed, ref } from "vue"
import DitherCanvas from "./DitherCanvas.vue"
import { bar, BLUE, BONE, DIM, ORANGE } from "../paint/art"
import { DATASETS, ENGINE, FILTERS, MODES, find, fmt, fmtLead } from "../data/bench"

const dataset = ref<string>("nytimes")
const mode = ref<string>("throughput, 4 threads")
const changedAt = ref(performance.now())
const since = () => changedAt.value
function pick(kind: "d" | "m", v: string) {
  if (kind === "d") dataset.value = v
  else mode.value = v
  changedAt.value = performance.now()
}

const groups = computed(() =>
  FILTERS.map((f) => {
    const s = find(dataset.value, mode.value, f.id)
    const top = s.qenlo[1]
    const lines = [
      { who: "Qenlo", qps: s.qenlo[0], label: `${fmt(s.qenlo[0])}–${fmt(s.qenlo[1])}`, color: ORANGE, frac: s.qenlo[0] / top, me: true },
    ]
    if (s.py) lines.push({ who: "Qenlo from Python", qps: s.py[0], label: `${fmt(s.py[0])}–${fmt(s.py[1])}`, color: BONE, frac: s.py[0] / top, me: true })
    lines.push({
      who: ENGINE[s.rival.name] + (s.rival.oneThread ? " (1 core)" : ""),
      qps: s.rival.qps,
      label: fmt(s.rival.qps),
      color: BLUE,
      frac: s.rival.qps / top,
      me: false,
    })
    if (!s.rival.oneThread && s.runner) lines.push({ who: ENGINE[s.runner.name], qps: s.runner.qps, label: fmt(s.runner.qps), color: DIM, frac: s.runner.qps / top, me: false })
    return { f, s, lines }
  }),
)
</script>

<template>
  <div class="board">
    <div class="chips" role="group" aria-label="Dataset">
      <button v-for="d in DATASETS" :key="d.id" :class="{ on: dataset === d.id }" :aria-pressed="dataset === d.id" @click="pick('d', d.id)">
        {{ d.label }} <small>{{ d.shape }}</small>
      </button>
    </div>
    <div class="chips" role="group" aria-label="Mode">
      <button v-for="m in MODES" :key="m.id" :class="{ on: mode === m.id }" :aria-pressed="mode === m.id" @click="pick('m', m.id)">{{ m.label }}</button>
    </div>

    <div class="groups">
      <article v-for="g in groups" :key="g.f.id" class="group">
        <header>
          <h3>{{ g.f.label }}</h3>
          <span class="lead">{{ fmtLead(g.s.lead) }} faster</span>
        </header>
        <p class="eligible">{{ fmt(g.s.eligible) }} rows searched</p>
        <div v-for="l in g.lines" :key="l.who" class="line" :class="{ me: l.me }">
          <span class="who">{{ l.who }}</span>
          <DitherCanvas class="bar" :paint="bar(l.frac, l.color, since)" :animate="false" :version="changedAt" :cell="3" />
          <span class="qps tabular">{{ l.label }}</span>
        </div>
      </article>
    </div>
    <p class="note">
      Queries per second, top 10, recall 1.000 for every Qenlo run. Qenlo shows the range over two runs and the lead uses the
      slower one. In the all-cores mode the rival is the fastest other engine on any number of cores.
    </p>
  </div>
</template>

<style scoped>
.chips { display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 10px; }
.chips button {
  font: inherit; font-size: 13px; color: var(--muted); background: transparent;
  border: 1px solid var(--line); border-radius: 999px; padding: 8px 14px; cursor: pointer;
}
.chips button small { opacity: 0.6; margin-left: 4px; }
.chips button.on { color: #0f1113; background: var(--chrome); border-color: transparent; }
.chips button:hover:not(.on) { color: var(--text); border-color: #3a3e44; }
.groups { display: grid; grid-template-columns: repeat(auto-fill, minmax(330px, 1fr)); gap: 14px; margin-top: 20px; }
.group { background: var(--panel); border: 1px solid var(--line); border-radius: 18px; padding: 18px 18px 14px; }
.group header { display: flex; justify-content: space-between; align-items: baseline; gap: 12px; }
.group h3 { font-size: 14px; margin: 0; font-weight: 700; color: var(--text); }
.lead { font-family: var(--display); font-size: 15px; color: var(--orange); white-space: nowrap; }
.eligible { color: var(--muted); font-size: 12px; margin: 4px 0 12px; }
.line { display: grid; grid-template-columns: 118px 1fr auto; gap: 10px; align-items: center; margin: 7px 0; font-size: 12px; }
.who { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.line.me .who { color: var(--text); }
.bar { height: 14px; }
.qps { color: var(--muted); min-width: 92px; text-align: right; }
.line.me .qps { color: var(--text); }
.note { color: var(--muted); font-size: 12px; margin-top: 16px; max-width: 78ch; }
@media (max-width: 520px) {
  .groups { grid-template-columns: 1fr; }
  .line { grid-template-columns: 92px 1fr auto; }
  .qps { min-width: 0; }
}
</style>
