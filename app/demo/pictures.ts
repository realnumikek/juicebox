// Pictures and moving screens for the demo, all drawn on the spot.

const svg = (width: number, height: number, body: string) =>
  `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" width="${width}" height="${height}">${body}</svg>`)}`

const hills = (sky: [string, string], sun: string, land: string[]) =>
  svg(1200, 750, `
    <defs><linearGradient id="s" x2="0" y2="1"><stop stop-color="${sky[0]}"/><stop offset="1" stop-color="${sky[1]}"/></linearGradient></defs>
    <rect width="1200" height="750" fill="url(#s)"/><circle cx="820" cy="330" r="92" fill="${sun}"/>
    ${land.map((color, i) => `<path fill="${color}" d="M0 ${430 + i * 95} Q 250 ${330 + i * 100} 520 ${440 + i * 90} T 1200 ${400 + i * 105} V750 H0Z"/>`).join('')}`)

const face = (back: string, skin: string, hair: string) =>
  svg(256, 256, `
    <rect width="256" height="256" fill="${back}"/><path d="M38 256c8-66 46-90 90-90s82 24 90 90z" fill="${hair}"/>
    <circle cx="128" cy="112" r="56" fill="${skin}"/><path d="M68 112c0-46 28-70 62-70s60 22 58 66c-20-6-34-20-40-34-14 22-44 36-80 38z" fill="${hair}"/>
    <circle cx="108" cy="118" r="6"/><circle cx="150" cy="118" r="6"/><path d="M110 140q18 14 36 0" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/>`)

export const pictures: Record<string, string> = {
  faceMia: face('#f3a5c0', '#f2cfae', '#5b2a1a'),
  faceKenji: face('#7fc7b4', '#e8bd93', '#1d1a22'),
  sunset: hills(['#2c2a5a', '#f0885c'], '#ffd9a0', ['#7a3e5c', '#4c2a4a', '#251a33']),
  morning: hills(['#9ad0e6', '#fdf0cf'], '#fff6d8', ['#8fb996', '#5f8f79', '#33594f']),
  desk: hills(['#0f2027', '#2c5364'], '#9be7ff', ['#203a43', '#16303a', '#0b1b22']),
}

/** What a shared screen shows: a small game, or somebody's editor. */
export function screen(kind: 'game' | 'code'): MediaStream {
  const canvas = document.createElement('canvas')
  canvas.width = 1280
  canvas.height = 720
  const pen = canvas.getContext('2d')!
  const stars = Array.from({ length: 90 }, (_, i) => [(i * 733) % 1280, (i * 397) % 720, 1 + (i % 3)] as const)

  const draw = {
    game(t: number) {
      pen.fillStyle = '#060a1c'
      pen.fillRect(0, 0, 1280, 720)
      for (const [x, y, depth] of stars) {
        pen.fillStyle = `rgb(255 255 255 / ${depth / 4})`
        pen.fillRect((((x - t * 0.04 * depth) % 1280) + 1280) % 1280, y, depth * 1.5, depth * 1.5)
      }
      for (let i = 0; i < 5; i++) {
        const x = 1380 - ((t * (0.09 + i * 0.02) + i * 330) % 1500)
        const y = 120 + i * 115 + Math.sin(t / 700 + i) * 30
        pen.fillStyle = ['#8d99ae', '#6c7a94', '#a3b1c9'][i % 3]!
        pen.beginPath()
        for (let a = 0; a < 9; a++) {
          const r = 34 + ((a * 17 + i * 11) % 16)
          pen.lineTo(x + Math.cos(a * 0.7 + t / 1500) * r, y + Math.sin(a * 0.7 + t / 1500) * r)
        }
        pen.fill()
      }
      const y = 360 + Math.sin(t / 600) * 130
      pen.fillStyle = '#ffa500'
      pen.beginPath()
      pen.moveTo(250, y)
      pen.lineTo(170, y - 34)
      pen.lineTo(190, y)
      pen.lineTo(170, y + 34)
      pen.fill()
      pen.fillStyle = '#7ee0ff'
      for (let i = 0; i < 4; i++) pen.fillRect(280 + ((t * 0.9 + i * 260) % 1000), y - 2, 34, 4)
      pen.font = '600 30px Bahnschrift'
      pen.fillStyle = '#fff'
      pen.fillText(`SCORE ${String(Math.floor(t / 40)).padStart(6, '0')}`, 40, 60)
    },
    code(t: number) {
      pen.fillStyle = '#1b1d23'
      pen.fillRect(0, 0, 1280, 720)
      pen.fillStyle = '#23262e'
      pen.fillRect(0, 0, 230, 720)
      const colors = ['#c792ea', '#82aaff', '#c3e88d', '#ffcb6b', '#89a0b5']
      for (let i = 0; i < 12; i++) {
        pen.fillStyle = i === 3 ? '#ffcb6b' : '#5c6675'
        pen.fillRect(30 + (i % 3) * 14, 40 + i * 30, 90 + ((i * 37) % 60), 9)
      }
      const typed = Math.floor(t / 90) % 60
      for (let line = 0; line < 21; line++) {
        let x = 280 + [0, 1, 2, 2, 1, 2, 3, 2][line % 8]! * 36
        for (let word = 0; word < 2 + (line % 4); word++) {
          const width = 40 + ((line * 53 + word * 71) % 110)
          pen.fillStyle = colors[(line + word * 2) % 5]!
          pen.fillRect(x, 44 + line * 31, line === 12 ? Math.min(width, Math.max(0, typed * 9 - (x - 280))) : width, 11)
          x += width + 16
        }
      }
      if (t % 1000 < 500) {
        pen.fillStyle = '#fff'
        pen.fillRect(290 + typed * 9, 412, 3, 20)
      }
    },
  }[kind]

  const step = (t: number) => {
    draw(t)
    requestAnimationFrame(step)
  }
  step(0)
  return canvas.captureStream(30)
}
