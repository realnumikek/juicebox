/** Opus is mono unless both descriptions ask for stereo on that line. */
export function withStereo(sdp: string, mids: string[]): string {
  return sdp
    .split(/(?=^m=)/m)
    .map((section) => {
      const mid = /^a=mid:(\S+)/m.exec(section)?.[1]
      const opus = /^a=rtpmap:(\d+) opus\//m.exec(section)?.[1]
      if (!mid || !opus || !mids.includes(mid)) return section
      return section.replace(new RegExp(`^a=fmtp:${opus} [^\\r\\n]*`, 'm'), '$&;stereo=1;sprop-stereo=1')
    })
    .join('')
}
