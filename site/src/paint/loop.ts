// One requestAnimationFrame loop shared by every dithered canvas on the page.
const live = new Set<(now: number) => void>()
let raf = 0

function loop(now: number) {
  live.forEach((f) => f(now))
  raf = live.size ? requestAnimationFrame(loop) : 0
}

export function join(f: (now: number) => void): () => void {
  live.add(f)
  if (!raf) raf = requestAnimationFrame(loop)
  return () => live.delete(f)
}

export const reducedMotion = typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches
