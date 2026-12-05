import { createSignal } from 'solid-js'
import { ReactionIndex } from '../lib/reactionIndex'
import type { TraceRecord } from '../types/generated/TraceRecord'
import type { WorkRecord } from '../types/generated/WorkRecord'

/** How many records of work are held. Mirrors `WORK_LOG_CAPACITY` in the hub. */
const WORK_CAPACITY = 5000
/** Work ids that traces wait on before their work arrives. A trace waits only briefly, so this is plenty. */
const WAITING_CAPACITY = 1000
/** How often views reading the index catch up with what arrived, at most */
const NOTIFY_INTERVAL_MS = 200

/**
 * What the run loop handled and what each caused, from `Work` and `Trace` messages. It's plain data rather than a
 * store, as records arrive many times a second: read `reactionsVersion()` to update with it.
 */
export const reactions = new ReactionIndex(WORK_CAPACITY, WAITING_CAPACITY)

const [version, setVersion] = createSignal(0)
/** Changes, at most every `NOTIFY_INTERVAL_MS`, when `reactions` has changed */
export const reactionsVersion = version

/**
 * Called just before views update with what arrived, each returning what to call once they have: for a view to keep
 * what's under the pointer where it is, say. Views update synchronously in between, as nothing else is running then.
 */
const updateHooks = new Set<() => () => void>()

/** Calls `hook` around each update of views reading `reactions`, until the returned function is called */
export function aroundReactionsUpdate(hook: () => () => void): () => void {
  updateHooks.add(hook)
  return () => updateHooks.delete(hook)
}

let notifyTimer: ReturnType<typeof setTimeout> | null = null
function changed() {
  if (notifyTimer !== null) return
  notifyTimer = setTimeout(() => {
    notifyTimer = null
    const afterUpdate = [...updateHooks].map((hook) => hook())
    setVersion((v) => v + 1)
    for (const after of afterUpdate) after()
  }, NOTIFY_INTERVAL_MS)
}

export function receiveWork(work: WorkRecord) {
  reactions.addWork(work)
  changed()
}

export function receiveReactionTrace(trace: TraceRecord) {
  reactions.addTrace(trace)
  changed()
}

/** Starts over from a snapshot's work and log */
export function resetReactions(work: WorkRecord[], log: TraceRecord[]) {
  reactions.reset(work, log)
  changed()
}
