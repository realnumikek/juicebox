// A small, safe subset of Markdown. Parsing produces plain data that components render as text and
// elements, so a message can never inject HTML.

export type Node =
  | { t: 'text'; text: string }
  | { t: 'bold' | 'italic' | 'strike' | 'spoiler' | 'quote'; children: Node[] }
  | { t: 'code'; text: string }
  | { t: 'block'; text: string; lang: string }
  | { t: 'link'; url: string }
  | { t: 'mention'; name: string }

const FENCE = /```(?:([\w+#-]{1,20})\n)?([\s\S]+?)```/g

export function parse(body: string): Node[] {
  const nodes: Node[] = []
  let last = 0
  for (const match of body.matchAll(FENCE)) {
    nodes.push(...parseLines(body.slice(last, match.index).replace(/\n$/, '')))
    nodes.push({ t: 'block', lang: match[1] ?? '', text: match[2]!.replace(/^\n|\n$/g, '') })
    last = match.index + match[0].length
  }
  nodes.push(...parseLines(last ? body.slice(last).replace(/^\n/, '') : body))
  return nodes
}

/** Splits off quoted lines, which start with "> ". */
function parseLines(text: string): Node[] {
  if (!text) return []
  const nodes: Node[] = []
  let run: string[] = []
  let quoted = false
  const flush = () => {
    if (!run.length) return
    const children = parseInline(run.join('\n'))
    if (quoted) nodes.push({ t: 'quote', children })
    else nodes.push(...children)
    run = []
  }
  for (const line of text.split('\n')) {
    const isQuote = line.startsWith('> ')
    if (isQuote !== quoted) {
      flush()
      quoted = isQuote
    }
    run.push(isQuote ? line.slice(2) : line)
  }
  flush()
  return nodes
}

// One alternative per construct, tried at each position from left to right. Emphasis has to hug its
// text, so that "2 * 3 * 4" and "snake_case_name" stay as they are.
const INLINE = new RegExp(
  [
    '(?<code>`[^`\\n]+`)',
    '(?<url>https?:\\/\\/[^\\s<>"]+)',
    '(?<bold>\\*\\*(?=\\S)[\\s\\S]*?\\S\\*\\*(?!\\*))',
    '(?<strike>~~(?=\\S)[\\s\\S]*?\\S~~)',
    '(?<spoiler>\\|\\|(?=\\S)[\\s\\S]*?\\S\\|\\|)',
    '(?<italic>\\*(?![\\s*])[^*]*[^\\s*]\\*(?!\\*)|(?<![\\p{L}\\p{N}_])_(?![\\s_])[^_]*[^\\s_]_(?![\\p{L}\\p{N}_]))',
    '(?<mention>(?<![\\p{L}\\p{N}_.@-])@[a-z0-9_.-]*[a-z0-9_])',
  ].join('|'),
  'giu',
)

function parseInline(text: string, depth = 0): Node[] {
  const nodes: Node[] = []
  const plain = (value: string) => {
    if (value) nodes.push({ t: 'text', text: value })
  }
  // Nesting this deep is only ever an attempt to break something.
  if (depth > 6) return [{ t: 'text', text }]
  let last = 0
  for (const match of text.matchAll(INLINE)) {
    const { code, url, bold, strike, spoiler, italic, mention } = match.groups!
    let length = match[0].length
    let node: Node
    if (code) node = { t: 'code', text: code.slice(1, -1) }
    else if (url) {
      const clean = trimUrl(url)
      length = clean.length
      node = { t: 'link', url: clean }
    } else if (bold) node = { t: 'bold', children: parseInline(bold.slice(2, -2), depth + 1) }
    else if (strike) node = { t: 'strike', children: parseInline(strike.slice(2, -2), depth + 1) }
    else if (spoiler) node = { t: 'spoiler', children: parseInline(spoiler.slice(2, -2), depth + 1) }
    else if (italic) node = { t: 'italic', children: parseInline(italic.slice(1, -1), depth + 1) }
    else node = { t: 'mention', name: mention!.slice(1).toLowerCase() }
    plain(text.slice(last, match.index))
    nodes.push(node)
    last = match.index + length
  }
  plain(text.slice(last))
  return nodes
}

/** Drops punctuation that belongs to the sentence, but keeps balanced parentheses as in wiki links. */
function trimUrl(url: string): string {
  for (;;) {
    const end = url.at(-1)!
    const unbalanced = end === ')' && url.split(')').length > url.split('(').length
    if (!/[.,;:!?'*_~|]/.test(end) && !unbalanced) return url
    url = url.slice(0, -1)
  }
}

/** Whether a message mentions this username, or everyone. */
export function mentions(body: string, username: string): boolean {
  const search = (nodes: Node[]): boolean =>
    nodes.some((node) => {
      if (node.t === 'mention') return node.name === username || node.name === 'everyone'
      return 'children' in node && search(node.children)
    })
  return body.includes('@') && search(parse(body))
}

const ONLY_EMOJI = /^(?:\p{RGI_Emoji}|\s){1,24}$/v

/** Messages of just a few emoji are shown large. */
export const isJumbo = (body: string) => body.length > 0 && ONLY_EMOJI.test(body)

/** One line of plain text for notifications and reply previews. */
export function plainText(body: string): string {
  const flatten = (nodes: Node[]): string =>
    nodes
      .map((node) => {
        if (node.t === 'link') return node.url
        if (node.t === 'mention') return `@${node.name}`
        // Previews must not give away what the author hid on purpose.
        if (node.t === 'spoiler') return '(spoiler)'
        if (node.t === 'quote') return ` ${flatten(node.children)} `
        if (node.t === 'block') return ` ${node.text} `
        return 'children' in node ? flatten(node.children) : node.text
      })
      .join('')
  return flatten(parse(body)).replace(/\s+/g, ' ').trim()
}
