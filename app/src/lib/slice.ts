// The juice logo: an orange slice in its curl of peel, 54 by 44 dots. Each row is a hexadecimal bitmap.

export const COLUMNS = 54
export const ROWS = 44

const BITMAP = `
0000000000000c 0000000000001e 0000000000001e 0000000000079e 00000000001fce 0000000000ffcf 0000000003ffcf 0000000007ffcf
000000001f0fcf 000000003e0fef 00000000ff7fef 00000000ffffef 000000000001cf 0000000000000f 00000000ffe00f 00000000fbffcf
00000300707fcf 00000f06387fcf 00003e279fffcf 00007e63cfffcf 0001fe73e3ff8f 0007ccf3f1ff9e 000f8cf3f8ff9e 003f98f19c7f1e
007f19f98e3f3c 01fe39f9cf1e3c 01ff7998ef867c 01fff39cffc0f8 18fff39cfff0f8 3c7ff31cfff1f0 3e3fe7fc7fe3e0 1f1fe7fe7fc7e0
0f87c7fe7f8fc0 07c3cffe3f1f80 03f0cfff3e3f00 01f80fff387e00 00fe0fff30fc00 007f03ff03f800 003fe0000fe000 000ff8003fc000
0007ffffff0000 0001fffffc0000 00007ffff00000 00000fffc00000`

/** Position of every dot, counted from the top left. */
export const DOTS: [x: number, y: number][] = BITMAP.trim()
  .split(/\s+/)
  .flatMap((row, y) =>
    [...BigInt(`0x${row}`).toString(2).padStart(COLUMNS, '0')].flatMap((bit, x): [number, number][] => (bit === '1' ? [[x, y]] : [])),
  )

/** All dots as one SVG path. Each is a line without length, which round line ends turn into a dot. */
export const PATH = DOTS.map(([x, y]) => `M${x + 0.5} ${y + 0.5}h0`).join('')

/** "juicebox" in the lettering of the logo. */
export const WORDMARK = String.raw`
   88             88                         88
   ""             ""                         88
                                             88
   88 88       88 88  ,adPPYba,  ,adPPYba,   88,dPPYba,   ,adPPYba,  8b,     ,d8
   88 88       88 88 a8"     "" a8P_____88   88P'    "8a a8"     "8a  ${'`'}Y8, ,8P'
   88 88       88 88 8b         8PP"""""""   88       d8 8b       d8    )888(
   88 "8a,   ,a88 88 "8a,   ,aa "8b,   ,aa   88b,   ,a8" "8a,   ,a8"  ,d8" "8b,
   88  ${'`'}"YbbdP'Y8 88  ${'`'}"Ybbd8"'  ${'`'}"Ybbd8"'   8Y"Ybbd8"'   ${'`'}"YbbdP"'  8P'     ${'`'}Y8
  ,88
888P"`.slice(1)
