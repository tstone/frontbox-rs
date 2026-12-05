import type { ReactionNode } from '../../lib/reactionIndex'
import { shortName } from '../../lib/format'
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
  /** A short form of the value it carried, such as a state's new value: "= 2" */
  value: string | null
  /** What there is to show about it in full: an event's body, a state's value */
  body: unknown
  /** The traces that say what it was, rather than what it caused, so aren't listed among its effects */
  own: Set<TraceRecord>
  /** Which log category's color it's marked with */
  category: 'event' | 'switch' | 'driver' | 'system'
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
  CreateTimer: 'started a timer',
  CancelTimer: 'cancelled a timer',
  SetTimerPaused: 'paused or resumed a timer',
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
  Timer: 'timer fired',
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

/** Traces a system sends through its own context, so their `system` is the system they're about */
export function sentBySystem(record: TraceRecord): boolean {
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

export function describeWork(node: ReactionNode): WorkDescription {
  const work = node.work
  const own = new Set<TraceRecord>()
  const events = tracesOf(node, 'Event')
  const description = (parts: Partial<WorkDescription>): WorkDescription => ({
    what: PHRASES[work.label] ?? words(work.label),
    subject: null,
    value: null,
    body: undefined,
    own,
    category: 'system',
    ...parts,
  })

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
        category: 'event',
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
        category: 'switch',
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
    case 'StartRoutine':
      return description({ what: 'started', subject: shortName(work.type_name ?? 'a routine') })
    case 'Timer':
    case 'Tick':
      return description({ category: work.label === 'Timer' ? 'driver' : 'system' })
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
 * goes under the system that queued it. A trace goes under the system that sent it when a system sends that kind
 * itself; the run loop sends the rest (activity changes, spawns, routines), so they go under it, as their `system` is
 * only who the work was for.
 */
export function effectGroups(node: ReactionNode, own: Set<TraceRecord>): Map<EffectGroupKey, Effect[]> {
  const effects: Effect[] = [...node.traces.filter((record) => !own.has(record)), ...node.children]
  effects.sort((a, b) => loopUs(a) - loopUs(b))
  const groups = new Map<EffectGroupKey, Effect[]>([['run loop', []]])
  for (const effect of effects) {
    const key = groupKey(effect)
    const group = groups.get(key)
    if (group) group.push(effect)
    else groups.set(key, [effect])
  }
  if (groups.get('run loop')!.length === 0) groups.delete('run loop')
  return groups
}

function groupKey(effect: Effect): EffectGroupKey {
  if (isWork(effect)) return effect.work.by ?? 'run loop'
  return sentBySystem(effect) && effect.system !== null ? effect.system : 'run loop'
}

const loopUs = (effect: Effect) => (isWork(effect) ? effect.work.loop_us : effect.loop_us)

/** How many effects `node` had, not counting the traces that say what it was */
export function effectCount(node: ReactionNode, own: Set<TraceRecord>): number {
  return node.children.length + node.traces.length - own.size
}

/**
 * Whether `node` changed nothing: no traces beyond the ones that say what it was, and no work other than setting a
 * state to the value it had. A switch change no system reacted to, or a tick where a system only set a state again.
 */
export function changedNothing(node: ReactionNode, own: Set<TraceRecord>): boolean {
  return node.traces.length === own.size && node.children.every(isUnchangedState)
}

/** Setting a state to the value it has, which sends no traces */
const isUnchangedState = (node: ReactionNode) => node.work.label === 'SetState' && node.traces.length === 0

/** A duration in microseconds, as µs or ms */
export function formatDuration(us: number): string {
  return us < 1000 ? `${us} µs` : `${(us / 1000).toFixed(us < 10_000 ? 2 : 1)} ms`
}

/** What a root is filtered by: what started it */
export function rootKind(node: ReactionNode): string {
  const work = node.work
  if (work.cause !== null) return 'Cause no longer held'
  if (work.label === 'Tick') return 'Ticks'
  if (work.label === 'Timer') return 'Timers'
  if (work.label === 'SwitchStateChange') return 'Switches'
  if (isConsoleCommand(work)) return 'Console'
  return 'Other'
}
