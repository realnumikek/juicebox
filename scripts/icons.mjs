// Builds the app's icons from the two drawings in app/src-tauri/icons:
//
//   node scripts/icons.mjs
//
// juicebox.svg shows the logo's individual dots. Up to 64 pixels they would blur, so those sizes come
// from juicebox-small.svg, where the dots merge into solid shapes. Both are drawn by draw-icon.mjs.

import { execSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const app = join(import.meta.dirname, '..', 'app')
const icons = join(app, 'src-tauri', 'icons')
const work = mkdtempSync(join(tmpdir(), 'icons-'))

function render(drawing, sizes) {
  const out = join(work, drawing)
  const wanted = sizes.map((size) => `-p ${size}`).join(' ')
  execSync(`npx tauri icon "${join(icons, `${drawing}.svg`)}" -o "${out}" ${wanted}`, { cwd: app, stdio: 'ignore' })
  return sizes.map((size) => ({ size, file: join(out, `${size}x${size}.png`) }))
}

const all = [...render('juicebox-small', [16, 20, 24, 32, 40, 48, 64]), ...render('juicebox', [128, 256, 512])]

// An .ico file is a list of images. Windows reads PNG data at every size.
const images = all.filter(({ size }) => size <= 256).map(({ size, file }) => ({ size, png: readFileSync(file) }))
const head = Buffer.alloc(6 + 16 * images.length)
head.writeUInt16LE(1, 2)
head.writeUInt16LE(images.length, 4)
let offset = head.length
images.forEach(({ size, png }, i) => {
  const at = 6 + 16 * i
  head.writeUInt8(size % 256, at) // 256 is written as 0
  head.writeUInt8(size % 256, at + 1)
  head.writeUInt16LE(1, at + 4)
  head.writeUInt16LE(32, at + 6)
  head.writeUInt32LE(png.length, at + 8)
  head.writeUInt32LE(offset, at + 12)
  offset += png.length
})
writeFileSync(join(icons, 'icon.ico'), Buffer.concat([head, ...images.map(({ png }) => png)]))

const file = (size) => all.find((image) => image.size === size).file
copyFileSync(file(32), join(icons, '32x32.png'))
copyFileSync(file(128), join(icons, '128x128.png'))
copyFileSync(file(512), join(icons, 'icon.png'))
rmSync(work, { recursive: true })
console.log(`icon.ico with ${images.map(({ size }) => size).join(', ')} pixels`)
