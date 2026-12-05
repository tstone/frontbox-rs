import { createMemo, createSignal, For, Show } from 'solid-js'
import JsonView from '../../../components/JsonView'
import SystemLink from '../../../components/SystemLink'
import { traceSummary } from '../../../components/TraceRow'
import { formatElapsed, traceBody, traceType } from '../../../lib/format'
import type { ReactionNode } from '../../../lib/reactionIndex'
import { systemName as systemNameOf } from '../../../state/console'
import type { TraceRecord } from '../../../types/generated/TraceRecord'
import { CATEGORIES, traceCategoryOf, workCategory, type RowCategory } from '../categories'
import { describeWork, formatDuration, rootSource } from '../describe'
import { operationWork } from './operationTree'

const NODE_WIDTH = 230
const NODE_HEIGHT = 40
const COLUMN_GAP = 64
const ROW_GAP = 8
const PAD = 16

/** A box in the graph: a piece of work, or a trace sent during one */
type FlowNode = {
  key: string
  column: number
  row: number
  /** Who did it, on the first line: a system, or what started the operation */
  who: number | string | null
  /** What it was, on the second */
  text: string
  category: RowCategory
  work: ReactionNode | null
  trace: TraceRecord | null
  parent: FlowNode | null
}

/**
 * An operation as a graph read left to right: what started it, then what that caused, by depth. Each column is a level
 * of cause and effect; boxes in a column are in order of their causes, then of time, so lines don't cross. Clicking a
 * box shows what it carried.
 */
export default function FlowView(props: { root: ReactionNode }) {
  const [selected, setSelected] = createSignal<FlowNode | null>(null)

  const layout = createMemo(() => {
    const { work } = operationWork(props.root)
    const columns: FlowNode[][] = []
    const byWork = new Map<ReactionNode, FlowNode>()
    const place = (node: Omit<FlowNode, 'row'>) => {
      const column = (columns[node.column] ??= [])
      const placed = { ...node, row: column.length }
      column.push(placed)
      return placed
    }
    // tree order puts each node's effects after it, so a column fills in its causes' order
    for (const item of work) {
      const description = describeWork(item.node)
      const parent = item.cause ? (byWork.get(item.cause) ?? null) : null
      const node = place({
        key: `w${item.node.work.id}`,
        column: item.depth,
        who: item.node.work.by ?? (item.depth === 0 ? rootSource(item.node.work) : null),
        text: [description.what, description.subject, description.after, description.value].filter((part) => part).join(' '),
        category: workCategory(item.node.work),
        work: item.node,
        trace: null,
        parent,
      })
      byWork.set(item.node, node)
      // its traces go in the next column ahead of the work it caused, which comes later in tree order
      for (const trace of item.traces) {
        const said = traceSummary(trace)
        place({
          key: `t${trace.seq}`,
          column: item.depth + 1,
          who: trace.system,
          text: said === '' ? traceType(trace) : `${traceType(trace)} ${said}`,
          category: traceCategoryOf(trace),
          work: null,
          trace,
          parent: node,
        })
      }
    }
    const nodes = columns.flat()
    const rows = Math.max(1, ...columns.map((column) => column.length))
    return {
      nodes,
      width: PAD * 2 + columns.length * (NODE_WIDTH + COLUMN_GAP) - COLUMN_GAP,
      height: PAD * 2 + rows * (NODE_HEIGHT + ROW_GAP),
    }
  })

  const x = (node: FlowNode) => PAD + node.column * (NODE_WIDTH + COLUMN_GAP)
  const y = (node: FlowNode) => PAD + node.row * (NODE_HEIGHT + ROW_GAP)

  return (
    <div class="flow-view">
      <div class="flow-graph">
        <svg width={layout().width} height={layout().height}>
          <For each={layout().nodes.filter((node) => node.parent)}>
            {(node) => {
              const x0 = x(node.parent!) + NODE_WIDTH
              const y0 = y(node.parent!) + NODE_HEIGHT / 2
              const x1 = x(node)
              const y1 = y(node) + NODE_HEIGHT / 2
              const bend = COLUMN_GAP / 2
              return <path class="flow-edge" d={`M${x0},${y0} C${x0 + bend},${y0} ${x1 - bend},${y1} ${x1},${y1}`} />
            }}
          </For>
          <For each={layout().nodes}>
            {(node) => (
              <g
                class="flow-node"
                classList={{ selected: selected() === node, trace: node.trace !== null }}
                transform={`translate(${x(node)},${y(node)})`}
                onClick={() => setSelected(selected() === node ? null : node)}
              >
                <rect width={NODE_WIDTH} height={NODE_HEIGHT} rx="4" />
                <rect width="4" height={NODE_HEIGHT} style={{ fill: CATEGORIES[node.category].color }} />
                <text x="10" y="15" class="who">
                  {node.who === null ? 'Run loop' : typeof node.who === 'string' ? node.who : systemNameShort(node.who)}
                </text>
                <text x="10" y="31" class="what">
                  {clip(node.text, 32)}
                </text>
                <title>{node.text}</title>
              </g>
            )}
          </For>
        </svg>
      </div>
      <aside class="flow-detail">
        <Show when={selected()} fallback={<p class="empty">Click a box to see what it carried.</p>}>
          {(node) => <FlowDetail node={node()} />}
        </Show>
      </aside>
    </div>
  )
}

function FlowDetail(props: { node: FlowNode }) {
  const body = () =>
    props.node.work ? describeWork(props.node.work).body : props.node.trace ? traceBody(props.node.trace) : undefined
  return (
    <div>
      <h4>{props.node.text}</h4>
      <dl>
        <dt>By</dt>
        <dd>
          {props.node.who === null ? (
            'The run loop'
          ) : typeof props.node.who === 'string' ? (
            props.node.who
          ) : (
            <SystemLink id={props.node.who} />
          )}
        </dd>
        <Show when={props.node.work}>
          {(work) => (
            <>
              <dt>Work</dt>
              <dd class="mono">
                #{work().work.id} {work().work.label}
              </dd>
              <dt>Handled</dt>
              <dd class="mono">
                {formatElapsed(work().work.at_ms)}, took {formatDuration(work().work.duration_us)}
              </dd>
            </>
          )}
        </Show>
        <Show when={props.node.trace}>
          {(trace) => (
            <>
              <dt>Trace</dt>
              <dd class="mono">{traceType(trace())}</dd>
            </>
          )}
        </Show>
      </dl>
      <Show when={body() !== undefined && body() !== null} fallback={<p class="empty">Nothing carried</p>}>
        <JsonView data={body()} />
      </Show>
    </div>
  )
}

/** Cut to `length` characters, ending in an ellipsis when cut */
function clip(text: string, length: number): string {
  return text.length > length ? `${text.slice(0, length - 1)}…` : text
}

/** A system's name, short enough for a box */
function systemNameShort(id: number): string {
  return clip(systemNameOf(id), 30)
}
