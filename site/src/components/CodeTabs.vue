<script setup lang="ts">
import { ref } from "vue"

const props = defineProps<{ tabs: { id: string; label: string; code: string }[]; label: string }>()
const active = ref(props.tabs[0].id)
const copied = ref("")
async function copy(text: string, id: string) {
  try {
    await navigator.clipboard.writeText(text)
    copied.value = id
    setTimeout(() => (copied.value = ""), 1400)
  } catch {
    /* clipboard blocked; the text is still selectable */
  }
}
</script>

<template>
  <div class="tabs">
    <div class="bar" role="tablist" :aria-label="label">
      <button
        v-for="t in tabs"
        :key="t.id"
        role="tab"
        :aria-selected="active === t.id"
        :class="{ on: active === t.id }"
        @click="active = t.id"
      >
        {{ t.label }}
      </button>
      <button class="copy" @click="copy(tabs.find((t) => t.id === active)!.code, active)">
        {{ copied === active ? "Copied" : "Copy" }}
      </button>
    </div>
    <template v-for="t in tabs" :key="t.id">
      <pre v-show="active === t.id" role="tabpanel"><code>{{ t.code }}</code></pre>
    </template>
  </div>
</template>

<style scoped>
.tabs { background: #0b0c0e; border: 1px solid var(--line); border-radius: 16px; overflow: hidden; }
.bar { display: flex; gap: 4px; padding: 8px; border-bottom: 1px solid var(--line); align-items: center; }
.bar button {
  font: inherit; font-size: 12px; color: var(--muted); background: transparent; border: 0;
  border-radius: 999px; padding: 6px 12px; cursor: pointer;
}
.bar button.on { color: var(--text); background: #1d2024; }
.bar .copy { margin-left: auto; border: 1px solid var(--line); }
.bar .copy:hover { color: var(--text); }
pre { margin: 0; padding: 16px 18px; overflow-x: auto; font-size: 12px; line-height: 1.6; color: var(--text); }
</style>
