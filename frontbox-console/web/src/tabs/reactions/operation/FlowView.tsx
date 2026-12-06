import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from 'solid-js'
import Chip from '../../../components/Chip'
import JsonView from '../../../components/JsonView'
import SystemLink from '../../../components/SystemLink'
import { traceSummary } from '../../../components/TraceRow'
import { formatElapsed, traceBody, traceType } from '../../../lib/format'
import type { ReactionNode } from '../../../lib/reactionIndex'
import { systemName as systemNameOf } from '../../../state/console'
import type { TraceRecord } from '../../../types/generated/TraceRecord'
import { CATEGORIES, traceCategoryOf, workCategory, type RowCategory } from '../categories'
import { describeWork, formatDuration, rootSource } from '../describe'
import RecordBodies from '../RecordBodies'
import { isUnchangedState } from '../merge'
import { operationWork } from './operationTree'

const NODE_WIDTH = 230
const NODE_HEIGHT = 40
const COLUMN_GAP = 64
const ROW_GAP = 8
const PAD = 16
/** The closest and furthest the graph can be zoomed */
const MIN_SCALE = 0.1
const MAX_SCALE = 4
/** How far a press moves before it's a drag rather than a click */
const DRAG_PX = 4

/** A box in the graph: a piece of work, or a trace a system sent during one */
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
  /** Traces the run loop sent during the work, about what it did, shown with it rather than as boxes of their own */
  notes: TraceRecord[]
}

/**
 * An operation as a graph read left to right: what started it, then what that caused, by depth. Each column is a level
 * of cause and effect; boxes in a column are in order of their causes, then of time, so lines don't cross. The wheel
 * zooms around the pointer and dragging pans; it opens fitted to show everything. Clicking a box shows what it carried.
 */
export default function FlowView(props: { root: ReactionNode }) {
  let viewport!: HTMLDivElement
  const [selected, setSelected] = createSignal<FlowNode | null>(null)
  const [view, setView] = createSignal({ scale: 1, x: 0, y: 0 })
  const [size, setSize] = createSignal({ width: 0, height: 0 })
  // fitted until zoomed or panned, so it stays fitted as the window is resized
  const [fitted, setFitted] = createSignal(true)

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
        notes: item.traces.filter((trace) => trace.system === null),
      })
      byWork.set(item.node, node)
      // traces a system sent go in the next column ahead of the work it caused, which comes later in tree order
      for (const trace of item.traces.filter((trace) => trace.system !== null)) {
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
          notes: [],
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

  const fit = () => {
    const { width, height } = size()
    const graph = layout()
    if (width === 0) return
    const scale = Math.min(MAX_SCALE, Math.max(MIN_SCALE, Math.min(width / graph.width, height / graph.height, 1.5)))
    setView({ scale, x: (width - graph.width * scale) / 2, y: (height - graph.height * scale) / 2 })
    setFitted(true)
  }
  createEffect(on([size, layout], () => fitted() && fit()))

  /** Zooms by `factor`, keeping the point at (`px`, `py`) in the viewport where it is */
  const zoom = (factor: number, px: number, py: number) => {
    const { scale, x, y } = view()
    const next = Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale * factor))
    setFitted(false)
    setView({ scale: next, x: px - ((px - x) * next) / scale, y: py - ((py - y) * next) / scale })
  }

  onMount(() => {
    const observer = new ResizeObserver(() => setSize({ width: viewport.clientWidth, height: viewport.clientHeight }))
    observer.observe(viewport)
    onCleanup(() => observer.disconnect())
    // not passive, so nothing else scrolls
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const bounds = viewport.getBoundingClientRect()
      zoom(Math.exp(-e.deltaY * 0.0015), e.clientX - bounds.left, e.clientY - bounds.top)
    }
    viewport.addEventListener('wheel', onWheel, { passive: false })
    onCleanup(() => viewport.removeEventListener('wheel', onWheel))
  })

  // dragging pans; a press that doesn't move is a click on whatever was pressed
  let drag: { x: number; y: number; from: { x: number; y: number }; moved: boolean } | null = null
  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return
    drag = { x: e.clientX, y: e.clientY, from: { x: view().x, y: view().y }, moved: false }
  }
  const onPointerMove = (e: PointerEvent) => {
    if (!drag) return
    const dx = e.clientX - drag.x
    const dy = e.clientY - drag.y
    if (!drag.moved && Math.hypot(dx, dy) < DRAG_PX) return
    if (!drag.moved) viewport.setPointerCapture(e.pointerId)
    drag.moved = true
    setFitted(false)
    setView({ ...view(), x: drag.from.x + dx, y: drag.from.y + dy })
  }
  const onPointerUp = (e: PointerEvent) => {
    if (drag?.moved) {
      viewport.releasePointerCapture(e.pointerId)
      // the click that ends a drag isn't one
      viewport.addEventListener('click', (click) => click.stopPropagation(), { capture: true, once: true })
    }
    drag = null
  }

  return (
    <div class="flow-view">
      <div
        class="flow-graph"
        ref={viewport}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
      >
        <svg width="100%" height="100%">
          <g transform={`translate(${view().x},${view().y}) scale(${view().scale})`}>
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
                  classList={{
                    selected: selected() === node,
                    trace: node.trace !== null,
                    unchanged: node.work !== null && isUnchangedState(node.work),
                  }}
                  transform={`translate(${x(node)},${y(node)})`}
                  onClick={() => setSelected(selected() === node ? null : node)}
                >
                  <rect width={NODE_WIDTH} height={NODE_HEIGHT} rx="4" />
                  <rect width="4" height={NODE_HEIGHT} style={{ fill: CATEGORIES[node.category].color }} />
                  <text x="10" y="15" class="who">
                    {node.who === null ? 'Run loop' : typeof node.who === 'string' ? node.who : clip(systemNameOf(node.who), 30)}
                  </text>
                  <text x="10" y="31" class="what">
                    {clip(node.text, 32)}
                  </text>
                  <Show when={node.notes.length > 0}>
                    {/* a chip: how many more the run loop said about it */}
                    <g class="flow-chip" transform={`translate(${NODE_WIDTH - 30},5)`}>
                      <rect width="24" height="14" rx="7" />
                      <text x="12" y="10.5">
                        +{node.notes.length}
                      </text>
                    </g>
                  </Show>
                  <title>
                    {node.text}
                    {node.notes.length > 0 && `\n${node.notes.length} more from the run loop: ${node.notes.map(traceType).join(', ')}`}
                  </title>
                </g>
              )}
            </For>
          </g>
        </svg>
        <div class="flow-controls">
          <button type="button" onClick={() => zoom(1.4, size().width / 2, size().height / 2)} title="Zoom in">
            +
          </button>
          <button type="button" onClick={() => zoom(1 / 1.4, size().width / 2, size().height / 2)} title="Zoom out">
            −
          </button>
          <button type="button" onClick={fit} title="Show everything">
            Fit
          </button>
        </div>
      </div>
      <aside class="flow-detail">
        <Show when={selected()} keyed fallback={<p class="empty">Click a box to see what it carried.</p>}>
          {(node) => <FlowDetail node={node} />}
        </Show>
      </aside>
    </div>
  )
}

function FlowDetail(props: { node: FlowNode }) {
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
              <dt>Handled</dt>
              <dd class="mono">
                {formatElapsed(work().work.at_ms)}, took {formatDuration(work().work.duration_us)}
              </dd>
            </>
          )}
        </Show>
      </dl>
      <Show when={props.node.work}>{(work) => <RecordBodies node={work()} />}</Show>
      <Show when={props.node.trace}>
        {(trace) => (
          <section>
            <h5 class="mono">{traceType(trace())} trace</h5>
            <JsonView data={traceBody(trace())} />
          </section>
        )}
      </Show>
      <Show when={props.node.notes.length > 0}>
        <h5 class="flow-notes-title">
          Also from the run loop <Chip>{props.node.notes.length}</Chip>
        </h5>
        <For each={props.node.notes}>
          {(note) => (
            <p class="flow-note">
              <span class="mono">{traceType(note)}</span> {traceSummary(note)}
            </p>
          )}
        </For>
      </Show>
    </div>
  )
}

/** Cut to `length` characters, ending in an ellipsis when cut */
function clip(text: string, length: number): string {
  return text.length > length ? `${text.slice(0, length - 1)}…` : text
}
