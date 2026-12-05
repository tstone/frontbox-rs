import type { TraceRecord } from '../types/generated/TraceRecord'
import type { WorkRecord } from '../types/generated/WorkRecord'

/** Work the run loop handled, with what it caused */
export type ReactionNode = {
  work: WorkRecord
  /** The node of the work that caused it, or `null` for a root */
  parent: ReactionNode | null
  /** Work queued while it was handled, in the order it was handled */
  children: ReactionNode[]
  /** Traces sent during it, or queued during it by a system, in the order they arrived */
  traces: TraceRecord[]
  /** Goes up whenever a trace or work is added anywhere under it, so what's worked out from it can be cached */
  revision: number
  /** For a root, how much work is under it, at any depth (see `WorkRecord::root`) */
  descendants: number
}

/**
 * The work the run loop handled, by id, each with the work it caused and the traces sent during it. Roots are work
 * nothing held caused: from the machine, the console, a tick, or a timer, or work whose cause is no longer held.
 *
 * Records are added as they arrive. Traces sent during work arrive before its record, so they wait for it. When more
 * than `capacity` nodes are held, the oldest roots go, with everything under them.
 */
export class ReactionIndex {
  /** Every node held, by work id */
  readonly nodes = new Map<number, ReactionNode>()
  /** Oldest first */
  roots: ReactionNode[] = []
  /** Traces whose work hasn't arrived yet, by work id, oldest first */
  private waiting = new Map<number, TraceRecord[]>()
  private readonly capacity: number
  private readonly waitingCapacity: number

  constructor(capacity: number, waitingCapacity: number) {
    this.capacity = capacity
    this.waitingCapacity = waitingCapacity
  }

  get(id: number): ReactionNode | undefined {
    return this.nodes.get(id)
  }

  /** Whether `node` is a root whose cause is no longer held, rather than one nothing caused or a tick caused */
  causeDropped(node: ReactionNode): boolean {
    return node.parent === null && node.work.cause !== null && !node.work.on_tick
  }

  addWork(work: WorkRecord): ReactionNode {
    const parent = work.cause === null ? null : (this.nodes.get(work.cause) ?? null)
    const node: ReactionNode = { work, parent, children: [], traces: this.waiting.get(work.id) ?? [], revision: 0, descendants: 0 }
    this.waiting.delete(work.id)
    this.nodes.set(work.id, node)
    if (parent) {
      parent.children.push(node)
      changed(parent)
    } else this.roots.push(node)
    if (work.root !== work.id) {
      const root = this.nodes.get(work.root)
      if (root) root.descendants += 1
    }
    this.trim()
    return node
  }

  /** Adds a trace to the work it names. A trace outside of any work, as at boot, isn't held. */
  addTrace(trace: TraceRecord) {
    if (trace.work === null) return
    const node = this.nodes.get(trace.work)
    if (node) {
      node.traces.push(trace)
      changed(node)
      return
    }
    const waiting = this.waiting.get(trace.work)
    if (waiting) {
      waiting.push(trace)
      return
    }
    this.waiting.set(trace.work, [trace])
    if (this.waiting.size > this.waitingCapacity) {
      // Maps keep insertion order, so the first key is the oldest
      this.waiting.delete(this.waiting.keys().next().value!)
    }
  }

  /** Starts over with `work` and `traces`, each oldest first, as from a snapshot */
  reset(work: WorkRecord[], traces: TraceRecord[]) {
    this.nodes.clear()
    this.roots = []
    this.waiting.clear()
    // every trace waits for its work, which then takes them in the order they were sent
    for (const trace of traces) {
      if (trace.work === null) continue
      const waiting = this.waiting.get(trace.work)
      if (waiting) waiting.push(trace)
      else this.waiting.set(trace.work, [trace])
    }
    for (const record of work) this.addWork(record)
    // what's left is for work that's no longer held, or was never sent (a tick that only changed LEDs)
    this.waiting.clear()
  }

  /** Drops the oldest roots, with everything under them, until no more than `capacity` nodes are held */
  private trim() {
    let dropped = 0
    while (this.nodes.size > this.capacity && dropped < this.roots.length) {
      this.forget(this.roots[dropped])
      dropped += 1
    }
    if (dropped > 0) this.roots.splice(0, dropped)
  }

  private forget(node: ReactionNode) {
    this.nodes.delete(node.work.id)
    for (const child of node.children) this.forget(child)
  }
}

/** Marks `node` and everything above it as changed */
function changed(node: ReactionNode) {
  for (let at: ReactionNode | null = node; at; at = at.parent) at.revision += 1
}

/** The root `node` is under, or itself */
export function rootOf(node: ReactionNode): ReactionNode {
  let at = node
  while (at.parent) at = at.parent
  return at
}
