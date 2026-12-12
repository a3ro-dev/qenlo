// Paint functions for the page's dithered art. Each one fills a small RGBA
// buffer; DitherCanvas scales it up with hard pixels.
import type { RasterBuffer } from "../dither-kit/engine/raster"
import { hash21, fbm } from "../dither-kit/engine/noise"
import { paintWaves } from "../dither-kit/engine/waves"
import type { Rgb } from "../dither-kit/engine/palette"
import { reducedMotion } from "./loop"

export const BLUE: Rgb = [58, 142, 230]
export const DEEP: Rgb = [24, 62, 120]
export const ORANGE: Rgb = [255, 149, 51]
export const BONE: Rgb = [230, 226, 216]
export const DIM: Rgb = [46, 52, 60]

const clamp01 = (v: number) => (v < 0 ? 0 : v > 1 ? 1 : v)
const ease = (v: number) => 1 - Math.pow(1 - clamp01(v), 3)

function put(buf: RasterBuffer, x: number, y: number, c: Rgb) {
  if (x < 0 || y < 0 || x >= buf.width || y >= buf.height) return
  const i = (y * buf.width + x) * 4
  buf.data[i] = c[0]
  buf.data[i + 1] = c[1]
  buf.data[i + 2] = c[2]
  buf.data[i + 3] = 255
}

/** Light the cell when `level` clears the Bayer threshold at (x, y). */
function dot(buf: RasterBuffer, m: number[][], x: number, y: number, level: number, c: Rgb) {
  if (level > m[y & 3][x & 3]) put(buf, x, y, c)
}

type Pointer = { x: number; y: number; active: boolean }

/**
 * The hero poster: a stack of stored rows being scanned. Rows above the scan
 * line that cannot reach the top ten fade out, the rows that can are lit in
 * orange, and the ten result slots on the right fill as the scan passes.
 */
export function scanPoster(buf: RasterBuffer, t: number, m: number[][], p: Pointer) {
  const W = buf.width
  const H = buf.height
  const cycle = 7
  const ph = (t % cycle) / cycle
  const scan = ph * 1.18 * H
  const slotX = Math.floor(W * 0.86)
  const fieldW = slotX - 6
  const gx = p.active ? p.x : 0.38 + 0.08 * Math.sin(t * 0.3)
  const gy = p.active ? p.y : 0.45 + 0.06 * Math.cos(t * 0.23)
  const pitch = 3
  const nRows = Math.floor(H / pitch)
  // pick the ten best rows of this cycle
  const seed = Math.floor(t / cycle)
  const scores: number[] = []
  for (let r = 0; r < nRows; r++) scores.push(hash21(r * 1.7 + seed * 13.1, 7.3))
  const cut = [...scores].sort((a, b) => b - a)[Math.min(9, nRows - 1)]
  // haze
  for (let y = 0; y < H; y++) {
    for (let x = 0; x < W; x++) {
      const dx = x / W - gx
      const dy = (y / H - gy) * 1.4
      const g = Math.exp(-(dx * dx + dy * dy) * 5.5)
      const n = fbm(x * 0.03, y * 0.03, t * 0.08)
      dot(buf, m, x, y, g * 0.32 + n * 0.08, DEEP)
    }
  }
  let found = 0
  for (let r = 0; r < nRows; r++) {
    const y0 = r * pitch
    const len = Math.floor(fieldW * (0.35 + 0.65 * hash21(r * 3.1 + seed * 5.7, 1.9)))
    const s = scores[r]
    const passed = y0 + 1 < scan
    const winner = s >= cut
    if (passed && winner) found++
    for (let x = 4; x < 4 + len; x++) {
      const dx = x / W - gx
      const dy = (y0 / H - gy) * 1.4
      const g = Math.exp(-(dx * dx + dy * dy) * 3.2)
      for (let yy = 0; yy < 2; yy++) {
        const y = y0 + yy
        if (!passed) dot(buf, m, x, y, 0.28 + 0.6 * g, BLUE)
        else if (winner) dot(buf, m, x, y, 0.95, ORANGE)
        else dot(buf, m, x, y, 0.12 + 0.12 * g, BLUE)
      }
    }
  }
  // scan line with a soft glow above it
  const sy = Math.floor(scan)
  if (sy < H + 8) {
    for (let x = 0; x < fieldW + 4; x++) {
      put(buf, x, sy, BONE)
      for (let k = 1; k < 9; k++) dot(buf, m, x, sy - k, (1 - k / 9) * 0.55, ORANGE)
    }
  }
  // result slots
  const slotH = Math.max(3, Math.floor((H - 20) / 10) - 2)
  for (let k = 0; k < 10; k++) {
    const y0 = 10 + k * (slotH + 2)
    const on = k < found
    for (let y = y0; y < y0 + slotH; y++) {
      for (let x = slotX; x < W - 4; x++) {
        const edge = y === y0 || y === y0 + slotH - 1 || x === slotX || x === W - 5
        if (on) dot(buf, m, x, y, 0.92, ORANGE)
        else if (edge) dot(buf, m, x, y, 0.6, DIM)
      }
    }
  }
}

/** A horizontal bar that grows to `frac` of the width over the first second after `since`. */
export function bar(frac: number, color: Rgb, since: () => number) {
  return (buf: RasterBuffer, _t: number, m: number[][]) => {
    const grow = reducedMotion.value ? 1 : ease((performance.now() - since()) / 900)
    const w = Math.max(1, Math.round(buf.width * frac * grow))
    for (let y = 0; y < buf.height; y++) {
      for (let x = 0; x < w; x++) {
        const tail = x / Math.max(1, w)
        dot(buf, m, x, y, 0.45 + 0.55 * tail, color)
      }
    }
  }
}

/** A filled tile whose density follows `level` (0..1), with a lit rim. */
export function tile(level: number, color: Rgb) {
  return (buf: RasterBuffer, t: number, m: number[][]) => {
    const W = buf.width
    const H = buf.height
    for (let y = 0; y < H; y++) {
      for (let x = 0; x < W; x++) {
        const n = fbm(x * 0.12, y * 0.12, t * 0.15) * 0.15
        dot(buf, m, x, y, level * (0.55 + 0.45 * (1 - y / H)) + n - 0.05, color)
      }
    }
  }
}

/** Step art for the four stages of a query. */
export function stage(kind: 0 | 1 | 2 | 3) {
  return (buf: RasterBuffer, t: number, m: number[][]) => {
    const W = buf.width
    const H = buf.height
    const pitch = 3
    const n = Math.floor(H / pitch)
    for (let r = 0; r < n; r++) {
      const y0 = r * pitch + 1
      const h = hash21(r * 2.3, 4.1)
      const len = Math.floor(W * (0.4 + 0.55 * hash21(r, 9.2)))
      let c: Rgb = BLUE
      let lv = 0.55
      if (kind === 0) {
        // the filter leaves a few rows; the rest are never read
        const keep = h > 0.62
        c = keep ? BLUE : DIM
        lv = keep ? 0.9 : 0.35
      } else if (kind === 1) {
        // int8 screen: coarse blocks
        const sweep = ((t * 0.5) % 1.2) * n
        lv = r < sweep ? 0.35 + 0.6 * Math.round(h * 4) / 4 : 0.3
        c = r < sweep ? BLUE : DIM
      } else if (kind === 2) {
        // the bound: rows that can still reach the top ten stay
        const keep = h > 0.8
        c = keep ? ORANGE : DIM
        lv = keep ? 0.95 : 0.3
      } else {
        // FP64 rescore: the survivors, sorted
        if (r >= 10) continue
        c = r === 0 ? BONE : ORANGE
        lv = 0.95
        const l = Math.floor(W * (0.95 - r * 0.06))
        for (let x = 2; x < l; x++) for (let yy = 0; yy < 2; yy++) dot(buf, m, x, y0 + yy, lv, c)
        continue
      }
      for (let x = 2; x < len; x++) for (let yy = 0; yy < 2; yy++) dot(buf, m, x, y0 + yy, lv, c)
    }
  }
}

/** A slow wave field for the closing band. */
export function waves(buf: RasterBuffer, t: number, m: number[][], p: Pointer) {
  paintWaves(
    buf,
    {
      colors: [DEEP, BLUE, ORANGE, BONE],
      count: 22,
      amplitude: 0.5,
      frequency: 1.4,
      speed: 0.18,
      lineWidth: 0.34,
      glow: 1.3,
      opacity: 1,
      dither: 1,
      mouseStrength: 0.4,
    },
    t,
    m,
    p.active ? { x: p.x, y: p.y } : null,
  )
}
