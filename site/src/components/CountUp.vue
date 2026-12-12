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
  const t0 = performance.now()
  const step = (now: number) => {
    const k = reducedMotion.value ? 1 : Math.min(1, (now - t0) / 1200)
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
  <span ref="el" class="tabular">{{ prefix }}{{ shown.toFixed(decimals) }}{{ suffix }}</span>
</template>
