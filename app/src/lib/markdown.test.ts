import { describe, expect, test } from 'vitest'
import { dayName, fileSize } from './format'
import { isJumbo, mentions, parse, plainText } from './markdown'

const text = (value: string) => ({ t: 'text', text: value })

describe('parse', () => {
  test('plain text stays one node', () => {
    expect(parse('hello\nworld')).toEqual([text('hello\nworld')])
    expect(parse('')).toEqual([])
  })

  test('inline styles nest', () => {
    expect(parse('a **b _c_** d')).toEqual([
      text('a '),
      { t: 'bold', children: [text('b '), { t: 'italic', children: [text('c')] }] },
      text(' d'),
    ])
  })

  test.each(['2 * 3 * 4', 'snake_case_name', '** not bold **', '5 > 3', 'a||b', 'mail me@example.com', '~~'])(
    'leaves %j alone',
    (value) => expect(parse(value)).toEqual([text(value)]),
  )

  test('nothing is parsed inside code', () => {
    expect(parse('`**x** @sam`')).toEqual([{ t: 'code', text: '**x** @sam' }])
    expect(parse('look:\n```rust\nfn a() {}\n```\nok')).toEqual([
      text('look:'),
      { t: 'block', lang: 'rust', text: 'fn a() {}' },
      text('ok'),
    ])
  })

  test('links lose trailing punctuation but keep balanced parentheses', () => {
    expect(parse('see https://a.b/c_(d)_e, ok')[1]).toEqual({ t: 'link', url: 'https://a.b/c_(d)_e' })
    expect(parse('(https://a.b/c).')).toEqual([text('('), { t: 'link', url: 'https://a.b/c' }, text(').')])
    expect(parse('**https://a.b**')).toEqual([{ t: 'bold', children: [{ t: 'link', url: 'https://a.b' }] }])
  })

  test('script links are never links', () => {
    expect(parse('javascript:alert(1)')).toEqual([text('javascript:alert(1)')])
  })

  test('quotes group consecutive lines', () => {
    expect(parse('> a\n> b\nc')).toEqual([{ t: 'quote', children: [text('a\nb')] }, text('c')])
  })

  test('hostile input finishes quickly', () => {
    const start = performance.now()
    for (const piece of ['*', '**a', '||', '_a', '`', '~~ ', '> ', '```', '@', '(https://a.b/(', '**_~~||']) {
      parse(piece.repeat(4000 / piece.length))
    }
    expect(performance.now() - start).toBeLessThan(1500)
  })
})

test('mentions', () => {
  expect(mentions('hi @Sam!', 'sam')).toBe(true)
  expect(mentions('**@everyone** look', 'sam')).toBe(true)
  expect(mentions('hi @samuel', 'sam')).toBe(false)
  expect(mentions('`@sam`', 'sam')).toBe(false)
  expect(mentions('x@sam', 'sam')).toBe(false)
})

test('emoji-only messages', () => {
  expect(isJumbo('👍🏽 👨‍👩‍👧')).toBe(true)
  for (const other of ['', 'ok 👍', '123', '#']) expect(isJumbo(other)).toBe(false)
})

test('previews hide spoilers', () => {
  expect(plainText('**The** end:\n||he dies||')).toBe('The end: (spoiler)')
})

test('previews keep punctuation where it was', () => {
  expect(plainText('Hello **Bob**, see `x`.\n> quoted\nok')).toBe('Hello Bob, see x. quoted ok')
})

test('formatting', () => {
  const now = new Date(2026, 5, 15, 9).getTime()
  expect(dayName(new Date(2026, 5, 15, 0, 1).getTime(), now)).toBe('Today')
  expect(dayName(new Date(2026, 5, 14, 23, 59).getTime(), now)).toBe('Yesterday')
  expect([fileSize(500), fileSize(1536), fileSize(5 << 20), fileSize(1000 * 1024)]).toEqual(['500 B', '1.5 KB', '5.0 MB', '1.0 MB'])
})
