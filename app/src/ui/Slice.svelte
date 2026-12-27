<script lang="ts">
  import { untrack } from 'svelte'
  import { COLUMNS, DOTS, ROWS } from '../lib/slice'

  /** `dim` is switched off, `busy` ripples while waiting, `lit` lights up from the heart outwards. */
  let { mode, pitch = 6 }: { mode: 'dim' | 'busy' | 'lit'; pitch?: number } = $props()

  const DIM = 0.22
  const LEVELS = 12
  /** Distance from the point where the segments meet. */
  const distance = DOTS.map(([x, y]) => Math.hypot(x - 36, (y - 18) * 1.3))
  const level = new Float32Array(DOTS.length).fill(DIM)

  let canvas = $state<HTMLCanvasElement>()

  $effect(() => {
    const pen = canvas?.getContext('2d')
    if (!canvas || !pen) return
    const target = mode
    const size = untrack(() => pitch)
    const ratio = Math.min(devicePixelRatio, 2)
    canvas.width = COLUMNS * size * ratio
    canvas.height = ROWS * size * ratio
    pen.scale(ratio, ratio)
    const style = getComputedStyle(canvas)
    const [off, on] = [style.getPropertyValue('--raised'), style.getPropertyValue('--juice')]
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches

    const start = performance.now()
    let last = start
    let frame = 0

    function draw(now: number) {
      // The first frame can carry a time from before `start`, when starting took longer than a frame.
      const step = Math.max(0, now - last) / 160
      last = now
      let moving = target === 'busy'
      const groups: number[][] = Array.from({ length: LEVELS + 1 }, () => [])
      for (let i = 0; i < level.length; i++) {
        let goal = target === 'lit' ? 1 : DIM
        if (target === 'busy') goal += 0.6 * Math.max(0, Math.sin(distance[i]! * 0.17 - (now - start) * 0.005))
        const due = target !== 'lit' || now - start >= distance[i]! * 7
        const left = goal - level[i]!
        if (still) level[i] = goal
        else if (due && Math.abs(left) > 0.001) level[i]! += Math.sign(left) * Math.min(Math.abs(left), step)
        if (Math.abs(goal - level[i]!) > 0.001) moving = true
        groups[Math.round(level[i]! * LEVELS)]!.push(i)
      }
      pen!.clearRect(0, 0, COLUMNS * size, ROWS * size)
      groups.forEach((dots, index) => {
        if (!dots.length) return
        const value = index / LEVELS
        const radius = size * (0.2 + 0.16 * value)
        pen!.beginPath()
        for (const i of dots) {
          const [x, y] = DOTS[i]!
          pen!.moveTo((x + 0.5) * size + radius, (y + 0.5) * size)
          pen!.arc((x + 0.5) * size, (y + 0.5) * size, radius, 0, 7)
        }
        pen!.fillStyle = off
        pen!.fill()
        pen!.globalAlpha = Math.max(0, (value - DIM) / (1 - DIM))
        pen!.fillStyle = on
        pen!.fill()
        pen!.globalAlpha = 1
      })
      // Nothing runs once every dot has reached its brightness.
      if (moving && !still) frame = requestAnimationFrame(draw)
    }
    draw(start)
    return () => cancelAnimationFrame(frame)
  })
</script>

<canvas bind:this={canvas} style:width="{COLUMNS * pitch}px" style:height="{ROWS * pitch}px" aria-hidden="true"></canvas>

<style>
  canvas {
    display: block;
    max-width: 100%;
  }
</style>
