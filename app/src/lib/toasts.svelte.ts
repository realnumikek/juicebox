import { errorText } from './types'

export interface Toast {
  id: number
  text: string
  tone: 'info' | 'error'
}

export const toasts = $state<Toast[]>([])
let next = 0

export function toast(text: string, tone: Toast['tone'] = 'info') {
  // The same message twice in a row is noise.
  if (toasts.some((t) => t.text === text)) return
  const id = next++
  toasts.push({ id, text, tone })
  setTimeout(() => dismiss(id), tone === 'error' ? 8000 : 4500)
}

export function dismiss(id: number) {
  const index = toasts.findIndex((t) => t.id === id)
  if (index >= 0) toasts.splice(index, 1)
}

export const toastError = (error: unknown) => toast(errorText(error), 'error')
