import type { ReactionNode } from '../../lib/reactionIndex'
import type { TraceRecord } from '../../types/generated/TraceRecord'
import { describeWork } from './describe'

/*
 * Records that are one thing to a person, kept apart by the app: a system spawning is a `SpawnSystem` message, a
 * `SystemSpawned` trace, and a `SystemSpawned` event the run loop queues. Every view shows them as one entry, from
 * this one table of cases, rather than guessing.
 *
 * Two ways records are joined:
 * - Folded: work queued as plumbing for the work that caused it is folded into that work. What the folded work caused
 *   hangs off the work it's folded into.
 * - Absorbed: a trace sent during some work that says the same thing as work that work caused goes with that work,
 *   rather than standing beside it.
 *
 * Traces that say what their own work is (the `SystemSpawned` trace of a spawn, a `SetState`'s `StateChange` and
 * `StateChanged` event) are a work's `own`, in `describe.ts`.
 */

const SPAWNS = ['SpawnSystem', 'SpawnPublicSystem', 'ReplaceSystem']
const DESPAWNS = ['DespawnSystem', 'DespawnChild']
const ACTIVITY = ['ActivateChild', 'DeactivateChild', 'SystemActivityChanged']

/** Whether `child` is plumbing for `parent`, which it's folded into */
function folds(parent: ReactionNode, child: ReactionNode): boolean {
  const label = parent.work.label
  // queued by the run loop itself, not by a system reacting
  if (child.work.by !== null) return label === 'StartRoutine' && child.work.label === 'BeginRoutine'
  const event = child.work.label === 'EmitEvent' ? (child.work.type_name ?? '') : ''
  if (SPAWNS.includes(label)) return event.endsWith('::SystemSpawned')
  if (DESPAWNS.includes(label)) return event.endsWith('::SystemDespawned')
  if (ACTIVITY.includes(label)) return event.endsWith('::SystemReactivated') || event.endsWith('::SystemDeactivated')
  // the routine handed to its first participant once \`RoutineStarted\` has gone out
  if (label === 'StartRoutine') return child.work.label === 'BeginRoutine'
  return false
}

/** Whether `trace`, sent during the work that caused `child`, says the same as `child` */
function absorbs(child: ReactionNode, trace: TraceRecord): boolean {
  const work = child.work
  const event = trace.event
  if (work.label !== 'EmitEvent' || work.type_name === null) return false
  // a system becoming active or inactive, then the event saying so, for that system
  if ('SystemActiveStateChange' in event) {
    const kind = event.SystemActiveStateChange.active ? '::SystemReactivated' : '::SystemDeactivated'
    return work.by === null && work.type_name.endsWith(kind) && eventId(child) === event.SystemActiveStateChange.id
  }
  // a slot changing hands, then \`SlotChanged\` for that slot, from the system that changed it
  if ('SlotChange' in event) {
    return work.type_name.includes('::SlotChanged<') && work.type_name.includes(event.SlotChange.name) && work.by === trace.system
  }
  return false
}

/** The `id` an event carries, as the lifecycle events do */
function eventId(node: ReactionNode): number | null {
  for (const trace of node.traces) {
    if ('Event' in trace.event) {
      const body = trace.event.Event.event as { id?: unknown } | null
      return typeof body?.id === 'number' ? body.id : null
    }
  }
  return null
}

/** What a piece of work caused, with plumbing folded in and traces gone with the work they say the same as */
export type MergedEffects = {
  children: ReactionNode[]
  /** Setting a state to the value it had: listed, dimmed, but not counted as something it caused */
  unchanged: ReactionNode[]
  traces: TraceRecord[]
  /** Work folded into this, at any depth */
  folded: ReactionNode[]
  /** Traces each child took from this work */
  absorbed: Map<ReactionNode, TraceRecord[]>
}

const merged = new WeakMap<ReactionNode, { revision: number; effects: MergedEffects }>()

/** What `node` caused, as people see it. Worked out again only once something under it has changed. */
export function mergedEffects(node: ReactionNode): MergedEffects {
  const cached = merged.get(node)
  if (cached && cached.revision === node.revision) return cached.effects
  const own = describeWork(node).own
  const effects: MergedEffects = { children: [], unchanged: [], traces: [], folded: [], absorbed: new Map() }
  const traces = node.traces.filter((trace) => !own.has(trace))
  for (const child of node.children) {
    if (folds(node, child)) {
      const under = mergedEffects(child)
      effects.folded.push(child, ...under.folded)
      effects.children.push(...under.children)
      effects.unchanged.push(...under.unchanged)
      traces.push(...under.traces)
      for (const [work, taken] of under.absorbed) effects.absorbed.set(work, taken)
      continue
    }
    if (isUnchangedState(child)) effects.unchanged.push(child)
    else effects.children.push(child)
  }
  for (const child of effects.children) {
    const taken = traces.filter((trace) => absorbs(child, trace))
    if (taken.length > 0) effects.absorbed.set(child, taken)
  }
  const gone = new Set([...effects.absorbed.values()].flat())
  effects.traces = traces.filter((trace) => !gone.has(trace))
  merged.set(node, { revision: node.revision, effects })
  return effects
}

/** Setting a state to the value it has, which sends no traces and changes nothing */
export const isUnchangedState = (node: ReactionNode) => node.work.label === 'SetState' && node.traces.length === 0

/** Traces from the work that caused `node` that go with it (see `absorbs`) */
export function absorbedTraces(node: ReactionNode): TraceRecord[] {
  // work folded into its cause takes nothing: what it would have is its cause's (and asking would go round in a loop)
  if (node.parent && folds(node.parent, node)) return []
  let parent = node.parent
  // work folded into its cause takes its traces from what that's folded into, too
  while (parent?.parent && folds(parent.parent, parent)) parent = parent.parent
  return parent ? (mergedEffects(parent).absorbed.get(node) ?? []) : []
}

/** Every record one entry stands for: its work, the work folded into it, and the traces that say what they are */
export function mergedRecords(node: ReactionNode): { works: ReactionNode[]; traces: TraceRecord[] } {
  const works = [node, ...mergedEffects(node).folded]
  const traces = [...absorbedTraces(node), ...works.flatMap((work) => [...describeWork(work).own])]
  return { works, traces }
}

/** How many entries are under `node`, at any depth, as people see them: work and traces, merged */
export function mergedCount(node: ReactionNode): number {
  const cached = counts.get(node)
  if (cached && cached.revision === node.revision) return cached.count
  const effects = mergedEffects(node)
  const count = effects.traces.length + effects.children.reduce((sum, child) => sum + 1 + mergedCount(child), 0)
  counts.set(node, { revision: node.revision, count })
  return count
}

const counts = new WeakMap<ReactionNode, { revision: number; count: number }>()
