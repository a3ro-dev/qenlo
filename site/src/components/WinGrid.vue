<script setup lang="ts">
import { ref } from "vue"
import DitherCanvas from "./DitherCanvas.vue"
import { tile, ORANGE } from "../paint/art"
import { DATASETS, ENGINE, FILTERS, MODES, find, fmt, fmtLead, type Setup } from "../data/bench"

const hover = ref<Setup | null>(null)
const level = (lead: number) => 0.25 + 0.75 * Math.min(1, Math.log(lead) / Math.log(14))
</script>

<template>
  <div class="wins">
    <div v-for="d in DATASETS" :key="d.id" class="ds">
      <h3>{{ d.label }} <small>{{ d.shape }}</small></h3>
      <div class="grid">
        <span class="corner" />
        <span v-for="f in FILTERS" :key="f.id" class="col">{{ f.label }}</span>
        <template v-for="m in MODES" :key="m.id">
          <span class="row">{{ m.label }}</span>
          <button
            v-for="f in FILTERS"
            :key="f.id"
            class="cell"
            :aria-label="`${d.label}, ${m.label}, ${f.label}: ${fmtLead(find(d.id, m.id, f.id).lead)} faster`"
            @mouseenter="hover = find(d.id, m.id, f.id)"
            @focus="hover = find(d.id, m.id, f.id)"
            @mouseleave="hover = null"
          >
            <DitherCanvas class="fill" :paint="tile(level(find(d.id, m.id, f.id).lead), ORANGE)" :cell="4" :max-cols="40" :max-rows="24" />
            <span class="x">{{ fmtLead(find(d.id, m.id, f.id).lead) }}</span>
          </button>
        </template>
      </div>
    </div>
    <p class="detail" aria-live="polite">
      <template v-if="hover">
        {{ DATASETS.find((d) => d.id === hover!.dataset)!.label }}, {{ MODES.find((m) => m.id === hover!.mode)!.label.toLowerCase() }},
        {{ FILTERS.find((f) => f.id === hover!.filter)!.label.toLowerCase() }}: Qenlo {{ fmt(hover.qenlo[0]) }}–{{ fmt(hover.qenlo[1]) }}
        queries per second, {{ ENGINE[hover.rival.name] }} {{ fmt(hover.rival.qps) }}{{ hover.rival.oneThread ? " on one core" : "" }}.
      </template>
      <template v-else>Point at a square to see the numbers behind it.</template>
    </p>
  </div>
</template>

<style scoped>
.wins { display: grid; gap: 28px; }
.ds h3 { font-size: 14px; margin: 0 0 12px; color: var(--text); }
.ds h3 small { color: var(--muted); font-weight: 400; margin-left: 6px; }
.grid { display: grid; grid-template-columns: 150px repeat(6, minmax(0, 1fr)); gap: 6px; align-items: stretch; }
.col { font-size: 11px; color: var(--muted); align-self: end; padding-bottom: 4px; line-height: 1.3; }
.row { font-size: 12px; color: var(--muted); align-self: center; }
.cell {
  position: relative; height: 64px; border-radius: 10px; overflow: hidden; border: 1px solid var(--line);
  background: #14161a; padding: 0; cursor: default; font: inherit;
}
.cell:hover, .cell:focus-visible { border-color: var(--orange); outline: none; }
.fill { position: absolute; inset: 0; opacity: 0.85; }
.x {
  position: relative; font-family: var(--display); font-size: 15px; color: #0f1113; background: var(--bone);
  border-radius: 999px; padding: 3px 9px;
}
.detail { color: var(--muted); font-size: 13px; min-height: 2.6em; margin: 0; }
@media (max-width: 760px) {
  .grid { grid-template-columns: 90px repeat(6, minmax(0, 1fr)); gap: 4px; }
  .col { font-size: 9px; writing-mode: vertical-rl; transform: rotate(180deg); justify-self: center; }
  .row { font-size: 10px; }
  .cell { height: 46px; border-radius: 7px; }
  .x { font-size: 10px; padding: 2px 5px; }
}
</style>
