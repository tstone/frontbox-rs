import type { ReactionNode } from '../../../lib/reactionIndex'
import type { TraceRecord } from '../../../types/generated/TraceRecord'
import { describeWork, effectGroups, isWork } from '../describe'

/** A piece of work in an operation, with where it sits in the tree */
export type OperationWork = {
  node: ReactionNode
  depth: number
  /** The work that caused it, or `null` for the root */
  cause: ReactionNode | null
  /** The traces sent during it that aren't what says what it is, oldest first */
  traces: TraceRecord[]
}

/** An operation's work in tree order (each followed by what it caused, by who did it), and how far it spans in time */
export function operationWork(root: ReactionNode): { work: OperationWork[]; fromUs: number; toUs: number } {
  const work: OperationWork[] = []
  let fromUs = root.work.loop_us
  let toUs = root.work.loop_us + root.work.duration_us
  const visit = (node: ReactionNode, depth: number, cause: ReactionNode | null) => {
    const groups = effectGroups(node, describeWork(node).own)
    const effects = [...groups.values()].flat()
    const traces = effects.filter((effect): effect is TraceRecord => !isWork(effect))
    work.push({ node, depth, cause, traces })
    fromUs = Math.min(fromUs, node.work.loop_us)
    toUs = Math.max(toUs, node.work.loop_us + node.work.duration_us, ...traces.map((trace) => trace.loop_us))
    for (const effect of effects) if (isWork(effect)) visit(effect, depth + 1, node)
  }
  visit(root, 0, null)
  return { work, fromUs, toUs }
}
