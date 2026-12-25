import { expect, test } from 'vitest'
import { withStereo } from './sdp'

const section = (mid: number, ...rest: string[]) => ['m=audio 9 UDP/TLS/RTP/SAVPF 111', `a=mid:${mid}`, 'a=rtpmap:111 opus/48000/2', ...rest]
const sdp = (...lines: string[][]) => ['v=0', ...lines.flat(), ''].join('\r\n')
const mono = 'a=fmtp:111 minptime=10;useinbandfec=1'

test('only the chosen lines become stereo, and every line break survives', () => {
  // The first section ends with the settings line, the second has more after it.
  const before = sdp(section(0, mono), section(1, mono, 'a=sendonly'), section(2, mono))
  const after = sdp(section(0, `${mono};stereo=1;sprop-stereo=1`), section(1, `${mono};stereo=1;sprop-stereo=1`, 'a=sendonly'), section(2, mono))
  expect(withStereo(before, ['0', '1'])).toBe(after)
  expect(withStereo(before, [])).toBe(before)
})
