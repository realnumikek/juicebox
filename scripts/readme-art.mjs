// Draws the pictures around the README: a banner in the style of a dot display, and dividers.
//
//   node scripts/readme-art.mjs
//
// GitHub shows them as images, so they can't use fonts or scripts. The name is therefore made of dots
// like the logo, and it lights up with plain CSS.

import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const root = join(import.meta.dirname, '..')
const bitmap = /const BITMAP = `([^`]+)`/.exec(readFileSync(join(root, 'app', 'src', 'lib', 'slice.ts'), 'utf8'))[1]
const slice = bitmap.trim().split(/\s+/).flatMap((row, y) =>
  [...BigInt(`0x${row}`).toString(2).padStart(54, '0')].flatMap((bit, x) => (bit === '1' ? [[x, y]] : [])),
)

// ---- the name -------------------------------------------------------------------------------
// Strokes are two dots wide. Rows count from the top of a letter without a stem, such as "u".

const bowl = ['.######.', '########', '##....##', '##....##', '##....##', '##....##', '##....##', '##....##', '########', '.######.']
const letters = {
  j: { from: -4, rows: ['..##', '..##', '....', '....', ...Array(12).fill('..##'), '####', '###.'] },
  u: { from: 0, rows: [...Array(8).fill('##....##'), '########', '.######.'] },
  i: { from: -4, rows: ['##', '##', '..', '..', ...Array(10).fill('##')] },
  c: { from: 0, rows: [...bowl.slice(0, 3), '##......', '##......', '##......', '##......', ...bowl.slice(7)] },
  e: { from: 0, rows: [...bowl.slice(0, 4), '########', '########', '##......', ...bowl.slice(7)] },
  b: { from: -5, rows: [...Array(5).fill('##......'), '#######.', ...bowl.slice(1, 9), '#######.'] },
  o: { from: 0, rows: bowl },
  x: { from: 0, rows: ['##....##', '##....##', '.##..##.', '.######.', '..####..', '..####..', '.######.', '.##..##.', '##....##', '##....##'] },
}

function write(text, left, top) {
  const dots = []
  for (const letter of text) {
    const { from, rows } = letters[letter]
    rows.forEach((row, y) => [...row].forEach((c, x) => c === '#' && dots.push([left + x, top + from + y])))
    left += rows[0].length + 2
  }
  return dots
}

// ---- the banner -----------------------------------------------------------------------------

const PITCH = 8
const [columns, rows] = [160, 56]
const name = 'juicebox'
const nameWidth = [...name].reduce((n, letter) => n + letters[letter].rows[0].length + 2, -2)
const gap = 9
const left = Math.round((columns - 54 - gap - nameWidth) / 2)
const heart = [left + 36, 6 + 18]

const at = ([x, y]) => `M${x * PITCH + PITCH / 2} ${y * PITCH + PITCH / 2}h0`
/** Dots that light up together, as one line without length per dot. */
const waves = new Map()
const light = (dots, when) => {
  for (const dot of dots) {
    const wave = Math.round(when(dot) * 20) / 20
    waves.set(wave, (waves.get(wave) ?? '') + at(dot))
  }
}
// The slice lights up from the point where its segments meet, and then the name from left to right.
light(slice.map(([x, y]) => [x + left, y + 6]), ([x, y]) => 0.3 + Math.hypot(x - heart[0], (y - heart[1]) * 1.3) * 0.016)
const start = left + 54 + gap
light(write(name, start, 24), ([x]) => 0.9 + (x - start) * 0.011)

const banner = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${columns * PITCH} ${rows * PITCH}" role="img" aria-label="juicebox">
<style>
.on path{stroke:#ffa500;animation:on .35s ease-out both}
@keyframes on{from{stroke:#6b4405}60%{stroke:#ffd27a}}
@media (prefers-reduced-motion:reduce){.on path{animation:none}}
</style>
<defs>
<pattern id="off" width="${PITCH}" height="${PITCH}" patternUnits="userSpaceOnUse"><circle cx="${PITCH / 2}" cy="${PITCH / 2}" r="1.7" fill="#1c1204"/></pattern>
<clipPath id="edge"><rect width="100%" height="100%" rx="14"/></clipPath>
</defs>
<g clip-path="url(#edge)">
<rect width="100%" height="100%"/>
<rect width="100%" height="100%" fill="url(#off)"/>
<g class="on" fill="none" stroke-width="6" stroke-linecap="round">
${[...waves].sort(([a], [b]) => a - b).map(([wave, d]) => `<path style="animation-delay:${wave}s" d="${d}"/>`).join('\n')}
</g>
</g>
</svg>
`
writeFileSync(join(root, 'docs', 'banner.svg'), banner)

// ---- the dividers ---------------------------------------------------------------------------
// Ten seats, like in the app. One more is taken with every section. The background stays clear, so the
// free seats need a colour that shows on white and on black.

for (let taken = 1; taken <= 10; taken++) {
  const seats = Array.from({ length: 10 }, (_, i) =>
    i < taken
      ? `<circle cx="${14 + i * 30}" cy="14" r="9" fill="#ffa500"/>`
      : `<circle cx="${14 + i * 30}" cy="14" r="5" fill="#7d6238" fill-opacity=".45"/>`,
  )
  writeFileSync(join(root, 'docs', `seats-${taken}.svg`), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 298 28" width="298" height="28">${seats.join('')}</svg>\n`)
}
console.log(`banner: ${Math.round(banner.length / 1024)} KB`)
