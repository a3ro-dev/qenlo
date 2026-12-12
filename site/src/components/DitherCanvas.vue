<script setup lang="ts">
// A low-resolution canvas that a paint function fills cell by cell through the
// kit's 4x4 Bayer matrix, scaled up with nearest-neighbour sampling. All
// canvases share one animation loop, and each paints only while on screen.
import { onBeforeUnmount, onMounted, ref, watch } from "vue"
import { createRasterBuffer, type RasterBuffer } from "../dither-kit/engine/raster"
import { BAYER4 } from "../dither-kit/engine/pixel"
import { join, reducedMotion } from "../paint/loop"

export type Pointer = { x: number; y: number; active: boolean }
export type PaintFn = (buf: RasterBuffer, t: number, matrix: number[][], pointer: Pointer) => void

const props = withDefaults(
  defineProps<{
    paint: PaintFn
    cell?: number
    maxCols?: number
    maxRows?: number
    /** false: paint on mount, on resize and for 1.5 s after `version` changes */
    animate?: boolean
    version?: unknown
    label?: string
  }>(),
  { cell: 4, maxCols: 320, maxRows: 220, animate: true, version: () => 0, label: undefined },
)

const wrap = ref<HTMLDivElement>()
const canvas = ref<HTMLCanvasElement>()
let buf: RasterBuffer | null = null
let ctx: CanvasRenderingContext2D | null = null
let image: ImageData | null = null
let visible = false
let holdUntil = 0
let dirty = true
const pointer: Pointer = { x: 0.5, y: 0.5, active: false }
const start = performance.now()

function resize() {
  const el = wrap.value
  const cv = canvas.value
  if (!el || !cv) return
  const r = el.getBoundingClientRect()
  const cols = Math.max(4, Math.min(props.maxCols, Math.ceil(r.width / props.cell)))
  const rows = Math.max(4, Math.min(props.maxRows, Math.ceil(r.height / props.cell)))
  if (buf && buf.width === cols && buf.height === rows) return
  cv.width = cols
  cv.height = rows
  buf = createRasterBuffer(cols, rows)
  ctx = cv.getContext("2d")
  image = ctx ? ctx.createImageData(cols, rows) : null
  dirty = true
  holdUntil = performance.now() + 1500
}

function tick(now: number) {
  if (!buf || !ctx || !image || !visible) return
  const moving = !reducedMotion.value && (props.animate || now < holdUntil)
  if (!moving && !dirty) return
  // reduced motion: one settled frame, painted as if the animation had run for a while
  const t = reducedMotion.value ? 60 : (now - start) / 1000
  buf.data.fill(0)
  props.paint(buf, t, BAYER4, pointer)
  image.data.set(buf.data)
  ctx.putImageData(image, 0, 0)
  dirty = false
}

// a settled frame when the motion setting changes mid-visit
watch(reducedMotion, () => {
  dirty = true
})

watch(
  () => props.version,
  () => {
    dirty = true
    holdUntil = performance.now() + 1500
  },
)

function onMove(e: PointerEvent) {
  const cv = canvas.value
  if (!cv) return
  const r = cv.getBoundingClientRect()
  pointer.x = (e.clientX - r.left) / r.width
  pointer.y = (e.clientY - r.top) / r.height
  pointer.active = pointer.x >= 0 && pointer.x <= 1 && pointer.y >= 0 && pointer.y <= 1
}

let ro: ResizeObserver | null = null
let io: IntersectionObserver | null = null
let leave: (() => void) | null = null
onMounted(() => {
  resize()
  ro = new ResizeObserver(resize)
  io = new IntersectionObserver((es) => {
    visible = es.some((e) => e.isIntersecting)
    if (visible) {
      dirty = true
      if (!props.animate) holdUntil = Math.max(holdUntil, performance.now() + 1500)
    }
  })
  if (wrap.value) {
    ro.observe(wrap.value)
    io.observe(wrap.value)
  }
  addEventListener("pointermove", onMove, { passive: true })
  leave = join(tick)
})
onBeforeUnmount(() => {
  ro?.disconnect()
  io?.disconnect()
  removeEventListener("pointermove", onMove)
  leave?.()
})
</script>

<template>
  <div ref="wrap" class="dc" :role="label ? 'img' : undefined" :aria-label="label" :aria-hidden="label ? undefined : 'true'">
    <canvas ref="canvas" />
  </div>
</template>

<style scoped>
.dc { position: relative; overflow: hidden; }
canvas {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  image-rendering: pixelated;
}
</style>
