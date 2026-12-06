import type { ReactionNode } from '../../lib/reactionIndex'
import { shortName, traceType } from '../../lib/format'
import { traceSummary } from '../../components/TraceRow'
import { absorbedTraces, isUnchangedState, mergedEffects } from './merge'
import { machine, systemName } from '../../state/console'
import type { TraceEvent } from '../../types/generated/TraceEvent'
import type { TraceRecord } from '../../types/generated/TraceRecord'
import type { WorkRecord } from '../../types/generated/WorkRecord'

/** What a piece of work was, in plain words, from its label and the traces sent during it */
export type WorkDescription = {
  /** What was done, as a phrase following whoever did it: "emitted", "set", "Tick" */
  what: string
  /** The event, state, routine, or system it was about, by short name, if any */
  subject: string | null
  /** What follows the subject, as "fired" in "timer Pulse fired" */
  after: string | null
  /** A short form of the value it carried, such as a state's new value: "= 2" */
  value: string | null
  /** What there is to show about it in full: an event's body, a state's value */
  body: unknown
  /** The traces that say what it was, rather than what it caused, so aren't listed among its effects */
  own: Set<TraceRecord>
}

/** Labels of the console's commands to the app (`TracerControlEvent`) */
const CONSOLE_COMMANDS = new Set([
  'CloseSwitch',
  'OpenSwitch',
  'SetConfig',
  'PlaySound',
  'AuditionMusic',
  'EndAudition',
  'ReadPowerFilters',
])

/** What's done for each label without a description of its own, as a phrase */
const PHRASES: Record<string, string> = {
  CancelRoutine: 'cancelled a routine',
  CompleteRoutineStep: 'completed its routine step',
  HaltRoutine: 'halted the routine',
  BeginRoutine: 'began a routine',
  ConfigChanged: 'changed a config',
  DriverModeChange: 'changed a driver mode',
  SyncSwitchStates: 'Switch states synced',
  MachineDisconnected: 'Machine disconnected',
  MachineReconnected: 'Machine reconnected',
  Shutdown: 'shut down the app',
  SetConfig: 'set a config',
  PlaySound: 'played a sound',
  AuditionMusic: 'played a music track',
  EndAudition: 'stopped the music track',
  ReadPowerFilters: 'read the power filters',
  Tick: 'Tick',
}

/** A trace's payload, by its variant's name */
type Variant<K extends string> = TraceEvent extends infer E ? (E extends Record<K, infer V> ? V : never) : never

/** The traces sent during `node` of the variant `name`, oldest first */
function tracesOf<K extends string>(node: ReactionNode, name: K): { record: TraceRecord; data: Variant<K> }[] {
  const out: { record: TraceRecord; data: Variant<K> }[] = []
  for (const record of node.traces) {
    if (name in record.event) out.push({ record, data: (record.event as Record<K, Variant<K>>)[name] })
  }
  return out
}

/** Traces a system sends through its own context, as `ctx.report_status` does */
function sentBySystem(record: TraceRecord): boolean {
  return 'SystemStatusReported' in record.event || 'DriverStateChange' in record.event
}

export function isConsoleCommand(work: WorkRecord): boolean {
  return CONSOLE_COMMANDS.has(work.label)
}

/** Who started root work, when no system did */
export function rootSource(work: WorkRecord): string {
  if (work.label === 'Tick') return 'Run loop'
  if (isConsoleCommand(work)) return 'Console'
  if (work.label === 'SwitchStateChange' || work.label.startsWith('Machine') || work.label === 'SyncSwitchStates') {
    return 'Machine'
  }
  return 'Run loop'
}

/** When a timer fires: "in 500 ms", "every 120 ms", "3 times, every 50 ms" */
function timerSchedule(interval_ms: number, fires: number | null): string {
  if (fires === null) return `every ${interval_ms} ms`
  return fires === 1 ? `in ${interval_ms} ms` : `${fires} times, every ${interval_ms} ms`
}

/** "SetTimerPaused" becomes "set timer paused" */
function words(label: string): string {
  return label.replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase()
}

/** A value on one line, cut short */
function brief(value: unknown): string {
  const text = JSON.stringify(value)
  return text.length > 80 ? `${text.slice(0, 79)}…` : text
}

function eventBody(record: TraceRecord | undefined): unknown {
  return record && 'Event' in record.event ? record.event.Event.event : undefined
}

/** What `node` was, worked out again only once something under it has changed */
export function describeWork(node: ReactionNode): WorkDescription {
  const cached = descriptions.get(node)
  if (cached && cached.revision === node.revision) return cached.description
  const description = describe(node)
  descriptions.set(node, { revision: node.revision, description })
  return description
}

const descriptions = new WeakMap<ReactionNode, { revision: number; description: WorkDescription }>()

function describe(node: ReactionNode): WorkDescription {
  const work = node.work
  const own = new Set<TraceRecord>()
  const events = tracesOf(node, 'Event')
  const description = (parts: Partial<WorkDescription>): WorkDescription => ({
    what: PHRASES[work.label] ?? words(work.label),
    subject: null,
    after: null,
    value: null,
    body: undefined,
    own,
    ...parts,
  })

  // an event the run loop sent for something a trace from its cause already said (see `merge.ts`)
  const absorbed = absorbedTraces(node)
  for (const trace of absorbed) {
    if ('SystemActiveStateChange' in trace.event) {
      const { id, active } = trace.event.SystemActiveStateChange
      if (events[0]) own.add(events[0].record)
      return description({ what: active ? 'became active:' : 'became inactive:', subject: systemName(id), body: eventBody(events[0]?.record) })
    }
    if ('SlotChange' in trace.event) {
      if (events[0]) own.add(events[0].record)
      return description({ what: 'changed who holds', subject: shortName(trace.event.SlotChange.name), body: eventBody(events[0]?.record) })
    }
  }

  switch (work.label) {
    case 'EmitEvent':
    case 'EmitEventOriginFirst':
    case 'EmitEventToOthers': {
      const event = events.find((e) => e.data.type_name === work.type_name) ?? events[0]
      if (event) own.add(event.record)
      const what = { EmitEvent: 'emitted', EmitEventOriginFirst: 'emitted, to its origin first', EmitEventToOthers: 'emitted to the others' }[
        work.label
      ]
      return description({
        what,
        subject: shortName(work.type_name ?? event?.data.type_name ?? 'an event'),
        body: eventBody(event?.record),
      })
    }
    case 'SetState': {
      const change = tracesOf(node, 'StateChange')[0]
      const changed = events[0]
      if (change) own.add(change.record)
      if (changed) own.add(changed.record)
      const to = (eventBody(changed?.record) as { to?: unknown } | null | undefined)?.to
      const value = change ? change.data.value : to
      // setting a state to the value it has changes nothing, so neither is sent
      const shown = !change && !changed ? '(unchanged)' : value === undefined ? null : `= ${brief(value)}`
      return description({ what: 'set', subject: shortName(work.type_name ?? 'a state'), value: shown, body: value })
    }
    case 'SwitchStateChange':
    case 'CloseSwitch':
    case 'OpenSwitch': {
      const change = tracesOf(node, 'SwitchStateChange')[0]
      const event = events[0]
      if (change) own.add(change.record)
      if (event) own.add(event.record)
      const name = change
        ? (machine.hardware?.switches.by_id[change.data.switch_id]?.name ?? `switch ${change.data.switch_id}`)
        : null
      const state = change ? (change.data.state === 'Closed' ? 'closed' : 'opened') : null
      const verb = work.label === 'CloseSwitch' ? 'closed' : work.label === 'OpenSwitch' ? 'opened' : 'switch changed'
      return description({
        what: name ? `${name} ${state}` : verb,
        subject: event ? shortName(event.data.type_name) : null,
        body: eventBody(event?.record),
      })
    }
    case 'SpawnSystem':
    case 'SpawnPublicSystem':
    case 'ReplaceSystem': {
      const spawned = tracesOf(node, 'SystemSpawned')[0]
      if (spawned) own.add(spawned.record)
      const what = { SpawnSystem: 'spawned', SpawnPublicSystem: 'spawned public', ReplaceSystem: 'replaced itself with' }[work.label]
      return description({ what, subject: spawned ? shortName(spawned.data.name) : null, body: spawned?.data })
    }
    case 'DespawnSystem':
    case 'DespawnChild': {
      const despawned = tracesOf(node, 'SystemDespawned')[0]
      if (despawned) own.add(despawned.record)
      return description({
        what: work.label === 'DespawnChild' ? 'despawned its child' : 'despawned',
        subject: despawned ? systemName(despawned.data.id) : null,
        body: despawned?.data,
      })
    }
    case 'ActivateChild':
    case 'DeactivateChild':
    case 'SystemActivityChanged': {
      const change = tracesOf(node, 'SystemActiveStateChange')[0]
      if (change) own.add(change.record)
      const what =
        work.label === 'ActivateChild'
          ? 'activated its child'
          : work.label === 'DeactivateChild'
            ? 'deactivated its child'
            : change
              ? change.data.active
                ? 'became active:'
                : 'became inactive:'
              : 'activity changed'
      return description({ what, subject: change ? systemName(change.data.id) : null, body: change?.data })
    }
    case 'StartRoutine': {
      // the `RoutineStarted` trace, and the `RoutineStarted<…>` event sent as it starts, say the same
      for (const started of tracesOf(node, 'RoutineStarted')) own.add(started.record)
      const event = events.find((e) => e.data.type_name.includes('RoutineStarted<'))
      if (event) own.add(event.record)
      return description({ what: 'started', subject: shortName(work.type_name ?? 'a routine'), body: eventBody(event?.record) })
    }
    // the event a timer signals is named by apps that trace timers
    case 'Timer': {
      for (const fired of tracesOf(node, 'TimerFired')) own.add(fired.record)
      const completed = tracesOf(node, 'TimerCompleted')[0]
      if (completed) own.add(completed.record)
      const after = completed ? 'fired for the last time' : 'fired'
      return work.type_name
        ? description({ what: 'timer', subject: shortName(work.type_name), after })
        : description({ what: `timer ${after}` })
    }
    case 'CreateTimer': {
      const created = tracesOf(node, 'TimerCreated')[0]
      if (created) own.add(created.record)
      const signal = work.type_name ?? created?.data.signals[0]
      return description({
        what: signal ? 'started timer' : 'started a timer',
        subject: signal ? shortName(signal) : null,
        value: created ? timerSchedule(created.data.interval_ms, created.data.fires) : null,
        body: created?.data,
      })
    }
    case 'CancelTimer':
    case 'SetTimerPaused': {
      const changes = [...tracesOf(node, 'TimerCancelled'), ...tracesOf(node, 'TimerPaused'), ...tracesOf(node, 'TimerResumed')]
      for (const change of changes) own.add(change.record)
      const resumed = tracesOf(node, 'TimerResumed').length > 0
      const what = work.label === 'CancelTimer' ? 'cancelled' : resumed ? 'resumed' : 'paused'
      return work.type_name
        ? description({ what: `${what} timer`, subject: shortName(work.type_name) })
        : description({ what: work.label === 'CancelTimer' ? 'cancelled a timer' : `${what} a timer` })
    }
    case 'Tick':
      return description({})
    default:
      return description({ subject: work.type_name ? shortName(work.type_name) : null })
  }
}

/** Where an effect is grouped: under the system that did it, or `'run loop'` for what the run loop did itself */
export type EffectGroupKey = number | 'run loop'

/** An effect of work: work it caused, or a trace sent during it */
export type Effect = ReactionNode | TraceRecord

export const isWork = (effect: Effect): effect is ReactionNode => 'children' in effect

/**
 * What `node` caused, by who did it, the run loop first and then each system in the order it first acted. Child work
 * goes under the system that queued it, and a trace under the system that sent it through its context.
 */
export function effectGroups(node: ReactionNode): Map<EffectGroupKey, Effect[]> {
  const merged = mergedEffects(node)
  const effects: Effect[] = [...merged.traces, ...merged.children, ...merged.unchanged]
  effects.sort((a, b) => loopUs(a) - loopUs(b))
  const groups = new Map<EffectGroupKey, Effect[]>([['run loop', []]])
  for (const effect of effects) {
    const key = groupKey(effect, node)
    const group = groups.get(key)
    if (group) group.push(effect)
    else groups.set(key, [effect])
  }
  if (groups.get('run loop')!.length === 0) groups.delete('run loop')
  return groups
}

/**
 * A trace the run loop sends itself (activity changes, spawns, routines) has no `system`. Apps from before that was so
 * gave it the system the work was for, `node.work.by`, so one naming that system goes under the run loop unless it's a
 * kind a system sends.
 */
function groupKey(effect: Effect, node: ReactionNode): EffectGroupKey {
  if (isWork(effect)) return effect.work.by ?? 'run loop'
  const system = effect.system
  if (system === null) return 'run loop'
  return system !== node.work.by || sentBySystem(effect) ? system : 'run loop'
}

/**
 * What `node` is and the shape of what it caused, ignoring times, durations, ids, and values. Two roots with the same
 * signature are repeats of each other. Worked out again only once something under it has changed.
 */
export function signature(node: ReactionNode): string {
  const cached = signatures.get(node)
  if (cached && cached.revision === node.revision) return cached.signature
  const description = describeWork(node)
  const work = node.work
  let text = `${work.label}|${work.type_name ?? ''}|${work.by ?? ''}|${description.what}|${description.subject ?? ''}`
  for (const [key, effects] of effectGroups(node)) {
    text += `[${key}:`
    for (const effect of effects) text += isWork(effect) ? `(${signature(effect)})` : `<${traceShape(effect)}>`
    text += ']'
  }
  signatures.set(node, { revision: node.revision, signature: text })
  return text
}

const signatures = new WeakMap<ReactionNode, { revision: number; signature: string }>()

/** A trace's kind, and the event's type for an event */
function traceShape(record: TraceRecord): string {
  const event = record.event
  return 'Event' in event ? `Event:${event.Event.type_name}` : Object.keys(event)[0]
}

const loopUs = (effect: Effect) => (isWork(effect) ? effect.work.loop_us : effect.loop_us)

/** How many effects `node` had, as people see them (see `merge.ts`) */
export function effectCount(node: ReactionNode): number {
  const merged = mergedEffects(node)
  return merged.children.length + merged.traces.length
}

/**
 * Whether `node` changed nothing: no traces beyond the ones that say what it was, and no work other than setting a
 * state to the value it had. A switch change no system reacted to, or a tick where a system only set a state again.
 */
export function changedNothing(node: ReactionNode): boolean {
  // sent only when it changed something
  if (node.work.on_tick) return false
  const merged = mergedEffects(node)
  return merged.traces.length === 0 && merged.children.length === 0
}

/** A duration in microseconds, as µs, ms, or s */
export function formatDuration(us: number): string {
  if (us >= 1_000_000) return `${(us / 1_000_000).toFixed(1)} s`
  return us < 1000 ? `${us} µs` : `${(us / 1000).toFixed(us < 10_000 ? 2 : 1)} ms`
}

/** What a root is filtered by: what started it */
export function rootKind(node: ReactionNode): string {
  const work = node.work
  if (work.on_tick) return 'On a tick'
  if (work.cause !== null) return 'Cause no longer held'
  if (work.label === 'Timer') return 'Timers'
  if (work.label === 'SwitchStateChange') return 'Switches'
  if (isConsoleCommand(work)) return 'Console'
  return 'Other'
}

/** Effects named in a root's summary; the rest are counted */
const SUMMARY_EFFECTS = 2

/**
 * What `node` caused, in short, for its row: the first effects in words, by who did them, and how many more. "Bank set
 * TargetsDown = 2, Bank emitted BankDown, +1 more". Worked out again only once something under it has changed.
 */
export function effectSummary(node: ReactionNode): string {
  const cached = summaries.get(node)
  if (cached && cached.revision === node.revision) return cached.summary
  // setting a state to the value it had isn't something it did, in short
  const effects = [...effectGroups(node).values()].flat().filter((effect) => !isWork(effect) || !isUnchangedState(effect))
  const named = effects.slice(0, SUMMARY_EFFECTS).map(effectPhrase)
  if (effects.length > SUMMARY_EFFECTS) named.push(`+${effects.length - SUMMARY_EFFECTS} more`)
  const summary = named.join(', ')
  summaries.set(node, { revision: node.revision, summary })
  return summary
}

const summaries = new WeakMap<ReactionNode, { revision: number; summary: string }>()

/** One effect in words: "Bank emitted BankDown", "DriverStateChange drop_coil fired" */
function effectPhrase(effect: Effect): string {
  if (!isWork(effect)) {
    const said = traceSummary(effect)
    return said === '' ? traceType(effect) : `${traceType(effect)} ${said}`
  }
  const { what, subject, after, value } = describeWork(effect)
  const by = effect.work.by === null ? null : systemName(effect.work.by)
  return [by, what, subject, after, value].filter((part) => part !== null).join(' ')
}
