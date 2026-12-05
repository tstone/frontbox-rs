import { createSignal } from 'solid-js'
import { ReactionIndex } from '../lib/reactionIndex'
import type { TickBucket } from '../types/generated/TickBucket'
import type { TraceRecord } from '../types/generated/TraceRecord'
import type { WorkRecord } from '../types/generated/WorkRecord'

/** How many records of work are held. Mirrors `WORK_LOG_CAPACITY` in the hub. */
const WORK_CAPACITY = 5000
/** Work ids that traces wait on before their work arrives. A trace waits only briefly, so this is plenty. */
const WAITING_CAPACITY = 1000
/** Spans of ticks kept. Mirrors `BUCKETS_KEPT` in the hub. */
const TICK_BUCKETS_KEPT = 3000
/** Routine spans kept */
const ROUTINE_SPANS_KEPT = 500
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

/**
 * Ticks summed up over short spans of the run loop's time (`TickBucket`), oldest first. Plain data like `reactions`,
 * updated with it.
 */
export const tickSeries: TickBucket[] = []

/** A routine from when it started to when it ended, from its traces */
export type RoutineSpan = {
  routine: string
  origin: number
  fromUs: number
  /** `null` while it runs */
  toUs: number | null
  /** How it ended: "completed", "halted", "cancelled", "abandoned" */
  ending: string | null
  /** The participant that halted it */
  haltedBy: number | null
  /** The root of the work it started during, to open */
  work: number | null
}

/** Routines that started, oldest first. Plain data like `reactions`, updated with it. */
export const routineSpans: RoutineSpan[] = []

function followRoutine(trace: TraceRecord) {
  const event = trace.event
  const open = (routine: string) => routineSpans.findLast((span) => span.routine === routine && span.toUs === null)
  if ('RoutineStarted' in event) {
    routineSpans.push({
      routine: event.RoutineStarted.routine,
      origin: event.RoutineStarted.origin,
      fromUs: trace.loop_us,
      toUs: null,
      ending: null,
      haltedBy: null,
      work: trace.work,
    })
    if (routineSpans.length > ROUTINE_SPANS_KEPT) routineSpans.shift()
  } else if ('RoutineHalted' in event) {
    const span = open(event.RoutineHalted.routine)
    if (span) span.haltedBy = event.RoutineHalted.participant
  } else if ('RoutineCompleted' in event || 'RoutineAbandoned' in event) {
    const routine = 'RoutineCompleted' in event ? event.RoutineCompleted.routine : event.RoutineAbandoned.routine
    const span = open(routine)
    if (!span) return
    span.toUs = trace.loop_us
    span.ending =
      'RoutineAbandoned' in event
        ? 'abandoned'
        : { AllSteps: 'completed', Halted: 'halted', Cancelled: 'cancelled' }[event.RoutineCompleted.completion]
  }
}

let latestUs = 0
/** The latest time anything arrived for, in the run loop's time (`loop_us`): "now" for a timeline */
export const reactionsLatestUs = () => latestUs

export function receiveWork(work: WorkRecord) {
  reactions.addWork(work)
  latestUs = Math.max(latestUs, work.loop_us)
  changed()
}

export function receiveTickBuckets(buckets: TickBucket[]) {
  if (buckets.length === 0) return
  tickSeries.push(...buckets)
  if (tickSeries.length > TICK_BUCKETS_KEPT) tickSeries.splice(0, tickSeries.length - TICK_BUCKETS_KEPT)
  latestUs = Math.max(latestUs, buckets[buckets.length - 1].from_us)
  changed()
}

export function receiveReactionTrace(trace: TraceRecord) {
  reactions.addTrace(trace)
  followRoutine(trace)
  latestUs = Math.max(latestUs, trace.loop_us)
  changed()
}

/** Starts over from a snapshot's work, log, and tick series */
export function resetReactions(work: WorkRecord[], log: TraceRecord[], series: TickBucket[]) {
  reactions.reset(work, log)
  tickSeries.splice(0, tickSeries.length, ...series)
  routineSpans.length = 0
  for (const trace of log) followRoutine(trace)
  latestUs = Math.max(0, ...work.map((record) => record.loop_us), ...series.map((bucket) => bucket.from_us))
  changed()
}
