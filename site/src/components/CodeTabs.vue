<script setup lang="ts">
import { ref, useId } from "vue"

const props = defineProps<{ tabs: { id: string; label: string; code: string }[]; label: string }>()
const active = ref(props.tabs[0].id)
const copied = ref("")
const uid = useId()
const tabEls = ref<HTMLButtonElement[]>([])
let timer = 0
async function copy(text: string, id: string) {
  try {
    await navigator.clipboard.writeText(text)
    if (active.value !== id) return
    copied.value = id
    clearTimeout(timer)
    timer = window.setTimeout(() => (copied.value = ""), 1400)
  } catch {
    /* clipboard blocked; the text is still selectable */
  }
}
function onKey(e: KeyboardEvent, i: number) {
  const n = props.tabs.length
  const next = e.key === "ArrowRight" ? (i + 1) % n : e.key === "ArrowLeft" ? (i - 1 + n) % n : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1
  if (next < 0) return
  e.preventDefault()
  active.value = props.tabs[next].id
  tabEls.value[next]?.focus()
}
</script>

<template>
  <div class="tabs">
    <div class="bar">
      <div class="list" role="tablist" :aria-label="label">
        <button
          v-for="(t, i) in tabs"
          :key="t.id"
          ref="tabEls"
          :id="`${uid}-tab-${t.id}`"
          role="tab"
          :aria-selected="active === t.id"
          :aria-controls="`${uid}-panel-${t.id}`"
          :tabindex="active === t.id ? 0 : -1"
          :class="{ on: active === t.id }"
          @click="active = t.id"
          @keydown="onKey($event, i)"
        >
          {{ t.label }}
        </button>
      </div>
      <button class="copy" @click="copy(tabs.find((t) => t.id === active)!.code, active)">
        {{ copied === active ? "Copied" : "Copy" }}
      </button>
    </div>
    <template v-for="t in tabs" :key="t.id">
      <pre
        v-show="active === t.id"
        :id="`${uid}-panel-${t.id}`"
        role="tabpanel"
        :aria-labelledby="`${uid}-tab-${t.id}`"
        tabindex="0"
      ><code>{{ t.code }}</code></pre>
    </template>
  </div>
</template>

<style scoped>
.tabs { background: #0b0c0e; border: 1px solid var(--line); border-radius: 16px; overflow: hidden; }
.bar { display: flex; gap: 4px; padding: 8px; border-bottom: 1px solid var(--line); align-items: center; }
.list { display: flex; gap: 4px; }
.bar button {
  font: inherit; font-size: 12px; color: var(--muted); background: transparent; border: 0;
  border-radius: 999px; padding: 6px 12px; cursor: pointer;
}
.bar button.on { color: var(--text); background: #1d2024; }
.bar .copy { margin-left: auto; border: 1px solid var(--line); }
.bar .copy:hover { color: var(--text); }
pre { margin: 0; padding: 16px 18px; overflow-x: auto; font-size: 12px; line-height: 1.6; color: var(--text); }
</style>
