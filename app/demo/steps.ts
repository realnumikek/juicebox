// Operates the app the way a person would: by pressing what is on the screen.

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms))

async function until<T>(what: string, probe: () => T | null | undefined | false): Promise<T> {
  for (let i = 0; i < 100; i++) {
    const found = probe()
    if (found) return found
    await sleep(40)
  }
  throw new Error(`${what} never appeared`)
}

const isShown = (element: Element) => element.checkVisibility()

export const see = (selector: string) =>
  until(selector, () => [...document.querySelectorAll<HTMLElement>(selector)].findLast(isShown))

export const read = (text: string) => until(`"${text}"`, () => document.body.innerText.includes(text))

function button(label: string) {
  const all = [...document.querySelectorAll<HTMLButtonElement>('button')]
  return all.findLast(
    (b) => isShown(b) && !b.disabled && (b.getAttribute('aria-label') === label || b.innerText.trim() === label || b.title === label),
  )
}

export async function press(label: string) {
  const found = await until(`button "${label}"`, () => button(label))
  found.click()
  await sleep(30)
}

/** Waits until the screen has been drawn again, or a moment if nothing is drawn because the window is hidden. */
const drawn = () =>
  Promise.race([sleep(500), new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)))])

/** Shows the buttons that normally appear when the mouse is over a message. */
export async function pointAt(message: string, label: string) {
  const row = await until(`message "${message}"`, () =>
    [...document.querySelectorAll('article')].findLast((a) => a.querySelector<HTMLElement>('.body')?.innerText.includes(message)),
  )
  row.scrollIntoView({ block: 'center' })
  // Let the app notice the scrolling before anything else happens, as it would with a real mouse.
  await drawn()
  const found = row.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!
  found.focus({ focusVisible: false } as FocusOptions)
  return found
}

export async function type(label: string, text: string) {
  const field = await until(`field "${label}"`, () => {
    const named = [...document.querySelectorAll('.field')].find((f) => (f as HTMLElement).innerText.startsWith(label))
    return named?.querySelector<HTMLInputElement>('input, textarea') ?? document.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)
  })
  field.focus()
  field.value = text
  field.setSelectionRange?.(text.length, text.length)
  field.dispatchEvent(new Event('input', { bubbles: true }))
  await sleep(30)
}

/** Fails if something else lies on top of a button, so that a click would miss it. */
export async function reachable(label: string) {
  const found = await until(`button "${label}"`, () => button(label))
  const { x, y, width, height } = found.getBoundingClientRect()
  const top = document.elementFromPoint(x + width / 2, y + height / 2)
  if (!found.contains(top)) throw new Error(`button "${label}" is covered`)
}

export { sleep }
