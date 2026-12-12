<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue"
import { reducedMotion } from "../paint/loop"

const props = withDefaults(defineProps<{ to: number; decimals?: number; suffix?: string; prefix?: string }>(), {
  decimals: 0,
  suffix: "",
  prefix: "",
})
const el = ref<HTMLSpanElement>()
const shown = ref(reducedMotion.value ? props.to : 0)
let io: IntersectionObserver | null = null

function run() {
  let t0 = -1
  const step = (now: number) => {
    if (t0 < 0) t0 = now
    const k = reducedMotion.value ? 1 : Math.min(1, Math.max(0, (now - t0) / 1200))
    shown.value = props.to * (1 - Math.pow(1 - k, 3))
    if (k < 1) requestAnimationFrame(step)
  }
  requestAnimationFrame(step)
}

onMounted(() => {
  if (reducedMotion.value || !el.value) return
  io = new IntersectionObserver((es) => {
    if (es.some((e) => e.isIntersecting)) {
      io?.disconnect()
      run()
    }
  })
  io.observe(el.value)
})
onBeforeUnmount(() => io?.disconnect())
</script>

<template>
  <span ref="el" class="tabular"
    ><span aria-hidden="true">{{ prefix }}{{ shown.toFixed(decimals) }}{{ suffix }}</span
    ><span class="sr-only">{{ prefix }}{{ to.toFixed(decimals) }}{{ suffix }}</span></span
  >
</template>

<style scoped>
.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  padding: 0;
  margin: -1px;
  overflow: hidden;
  clip: rect(0, 0, 0, 0);
  white-space: nowrap;
  border: 0;
}
</style>
