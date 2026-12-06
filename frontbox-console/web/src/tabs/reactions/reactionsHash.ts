/**
 * The Reactions tab's part of the URL: `#reactions`, then the timeline's view, then the operation open, either left
 * out. `#reactions/view/{centre µs}/{µs a pixel}` is a view of the timeline, `#reactions/view/follow` is following now,
 * and `/op/{root id}` names the operation shown large. Both go in one hash so a link or reload brings back both.
 */
export type ReactionsHash = {
  view: { centerUs: number; usPerPx: number } | 'follow' | null
  op: number | null
}

const PREFIX = '#reactions'

export function parseReactionsHash(hash: string): ReactionsHash {
  const parsed: ReactionsHash = { view: null, op: null }
  if (!hash.startsWith(PREFIX)) return parsed
  const parts = hash.slice(PREFIX.length).split('/').filter((part) => part !== '')
  for (let i = 0; i < parts.length; i++) {
    if (parts[i] === 'view' && parts[i + 1] === 'follow') {
      parsed.view = 'follow'
      i += 1
    } else if (parts[i] === 'view') {
      const centerUs = Number(parts[i + 1])
      const usPerPx = Number(parts[i + 2])
      if (Number.isFinite(centerUs) && Number.isFinite(usPerPx) && usPerPx > 0) parsed.view = { centerUs, usPerPx }
      i += 2
    } else if (parts[i] === 'op') {
      const op = Number(parts[i + 1])
      if (Number.isFinite(op)) parsed.op = op
      i += 1
    }
  }
  return parsed
}

export function reactionsHash(state: ReactionsHash): string {
  let hash = PREFIX
  if (state.view === 'follow') hash += '/view/follow'
  else if (state.view) hash += `/view/${Math.round(state.view.centerUs)}/${Number(state.view.usPerPx.toPrecision(4))}`
  if (state.op !== null) hash += `/op/${state.op}`
  return hash
}
