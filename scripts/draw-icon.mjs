// Draws app/src-tauri/icons/juicebox.svg and juicebox-small.svg: the logo's slice on a tile in the
// style of macOS. Light falls from above, so the tile is brighter at the top, its rim catches the
// light, and the slice floats over it and casts a shadow.
//
//   node scripts/draw-icon.mjs && node scripts/icons.mjs

import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const root = join(import.meta.dirname, '..', 'app')
const bitmap = /const BITMAP = `([^`]+)`/.exec(readFileSync(join(root, 'src', 'lib', 'slice.ts'), 'utf8'))[1]
const dots = bitmap.trim().split(/\s+/).flatMap((row, y) =>
  [...BigInt(`0x${row}`).toString(2).padStart(54, '0')].flatMap((bit, x) => (bit === '1' ? [[x, y]] : [])),
)
const lit = new Set(dots.map(String))

/** The tile of macOS icons. Its sides are straight, and its corners bend gradually instead of switching
 *  from straight to round. The numbers describe that curve in multiples of the corner radius. */
function tile(size) {
  const r = size * 0.2237
  const [from, to] = [512 - size / 2, 512 + size / 2]
  const curve = [
    [[1.08849, 0], [0.86841, 0], [0.66993, 0.06549]],
    [[0.63149, 0.07491]],
    [[0.37282, 0.16906], [0.16906, 0.37282], [0.07491, 0.63149]],
    [[0, 0.86841], [0, 1.08849], [0, 1.52866]],
  ]
  // Each corner runs clockwise. Every second one is the mirror image, so it is walked backwards.
  const corners = [
    ([x, y]) => [to - x * r, from + y * r],
    ([x, y]) => [to - y * r, to - x * r],
    ([x, y]) => [from + x * r, to - y * r],
    ([x, y]) => [from + y * r, from + x * r],
  ]
  const text = (points) => points.map((point) => point.map((n) => n.toFixed(1)).join(' ')).join(' ')
  const parts = corners.map((place) => {
    const steps = curve.map((points) => `${points.length === 1 ? 'L' : 'C'}${text(points.map(place))}`)
    return `L${text([place([1.52866, 0])])}${steps.join('')}`
  })
  return `M${parts.join('').slice(1)}Z`
}

function icon({ size, pitch, dot, grid }) {
  const shape = tile(size)
  // The slice is heavier at the bottom right, so its middle isn't the middle of its box.
  const [left, top] = [512 - 27.6 * pitch, 512 - 22.4 * pitch]
  const place = ([x, y]) => `M${(left + (x + 0.5) * pitch).toFixed(1)} ${(top + (y + 0.5) * pitch).toFixed(1)}h0`
  const slice = dots.map(place).join('')
  const [y0, y1] = [512 - size / 2, 512 + size / 2]

  let unlit = ''
  if (grid) {
    const reach = Math.ceil(size / 2 / pitch) + 2
    for (let y = 22 - reach; y < 22 + reach; y++) {
      for (let x = 27 - reach; x < 27 + reach; x++) if (!lit.has(`${x},${y}`)) unlit += place([x, y])
    }
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
<defs>
<linearGradient id="base" gradientUnits="userSpaceOnUse" x1="0" y1="${y0}" x2="0" y2="${y1}"><stop offset="0" stop-color="#4b2204"/><stop offset=".5" stop-color="#1c0c02"/><stop offset="1" stop-color="#050200"/></linearGradient>
<radialGradient id="lamp" gradientUnits="userSpaceOnUse" cx="512" cy="${y0 - size * 0.08}" r="${size * 0.8}"><stop offset="0" stop-color="#ff9320" stop-opacity=".5"/><stop offset=".55" stop-color="#ff7a00" stop-opacity=".12"/><stop offset="1" stop-color="#ff7a00" stop-opacity="0"/></radialGradient>
<radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="560" cy="600" r="${size * 0.5}"><stop offset="0" stop-color="#ff7d00" stop-opacity=".3"/><stop offset="1" stop-color="#ff7d00" stop-opacity="0"/></radialGradient>
<linearGradient id="juice" gradientUnits="userSpaceOnUse" x1="0" y1="${top}" x2="0" y2="${top + 44 * pitch}"><stop offset="0" stop-color="#ffcf6b"/><stop offset=".4" stop-color="#ffa500"/><stop offset="1" stop-color="#f27a00"/></linearGradient>
<linearGradient id="rim" gradientUnits="userSpaceOnUse" x1="0" y1="${y0}" x2="0" y2="${y1}"><stop offset="0" stop-color="#ffe2ae" stop-opacity=".75"/><stop offset=".3" stop-color="#ffe2ae" stop-opacity=".12"/><stop offset=".75" stop-color="#ffe2ae" stop-opacity=".04"/><stop offset="1" stop-color="#ffb347" stop-opacity=".3"/></linearGradient>
<filter id="soft" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="16"/></filter>
<filter id="near" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="4"/></filter>
<filter id="far" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="22"/></filter>
<clipPath id="tile"><path d="${shape}"/></clipPath>
</defs>
<path d="${shape}" transform="translate(0 16)" fill="#000" fill-opacity=".5" filter="url(#soft)"/>
<g clip-path="url(#tile)">
<path d="${shape}" fill="url(#base)"/>
<path d="${shape}" fill="url(#lamp)"/>
${grid ? `<g fill="none" stroke-linecap="round" stroke-width="${pitch * 0.5}"><path d="${unlit}" transform="translate(0 1.6)" stroke="#ffb45a" stroke-opacity=".12"/><path d="${unlit}" stroke="#000" stroke-opacity=".34"/></g>` : ''}
<path d="${shape}" fill="url(#glow)"/>
<g fill="none" stroke-linecap="round" stroke-width="${pitch * dot}">
<path d="${slice}" transform="translate(0 30)" stroke="#000" stroke-opacity=".62" filter="url(#far)"/>
<path d="${slice}" transform="translate(0 9)" stroke="#000" stroke-opacity=".6" filter="url(#near)"/>
<path d="${slice}" transform="translate(0 5)" stroke="#8a3f00" stroke-width="${pitch * Math.max(dot, 1.4)}"/>
${grid ? `<path d="${slice}" stroke="#d66c00" stroke-width="${pitch * 1.4}"/>` : ''}
<path d="${slice}" stroke="url(#juice)"/>
${grid ? `<path d="${slice}" transform="translate(${-pitch * 0.1} ${-pitch * 0.17})" stroke="#fff1cf" stroke-opacity=".5" stroke-width="${pitch * 0.3}"/>` : ''}
</g>
<path d="${shape}" fill="none" stroke="url(#rim)" stroke-width="9"/>
</g>
</svg>
`
}

const write = (name, options) => writeFileSync(join(root, 'src-tauri', 'icons', `${name}.svg`), icon(options))
write('juicebox', { size: 872, pitch: 12.4, dot: 0.94, grid: true })
// Small sizes: a bigger tile and slice, and no texture that would only turn to noise.
write('juicebox-small', { size: 960, pitch: 14.6, dot: 1.6, grid: false })
