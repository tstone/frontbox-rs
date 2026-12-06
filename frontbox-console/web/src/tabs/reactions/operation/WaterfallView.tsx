import { createMemo, createSignal, For, onCleanup, onMount } from 'solid-js'
import { traceType } from '../../../lib/format'
import type { ReactionNode } from '../../../lib/reactionIndex'
import { systemName } from '../../../state/console'
import { CATEGORIES, traceCategoryOf, workCategory } from '../categories'
import { describeWork, formatDuration, rootSource } from '../describe'
import { isUnchangedState } from '../merge'
import { operationWork } from './operationTree'

const ROW_HEIGHT = 22
const LABEL_WIDTH = 320
const INDENT = 14
const AXIS_HEIGHT = 24
/** In the compressed scale, a quiet gap longer than this is drawn this many pixels wide */
const GAP_US = 200
const GAP_PX = 18

/**
 * An operation's work, one row each in tree order, indented by depth, with a bar from when it was handled for as long
 * as it took, on a shared time axis. A line from each piece of work's cause shows how long it waited in the queue after
 * its cause was handled. Traces are ticks on their work's row. The compressed scale draws quiet gaps narrow, so work
 * taking microseconds stays visible between gaps of milliseconds.
 */
export default function WaterfallView(props: { root: ReactionNode }) {
  let container!: HTMLDivElement
  const [width, setWidth] = createSignal(800)
  const [compressed, setCompressed] = createSignal(true)
  onMount(() => {
    // less the padding, so the plot fits without scrolling
    const observer = new ResizeObserver(() => setWidth(container.clientWidth - 24))
    observer.observe(container)
    onCleanup(() => observer.disconnect())
  })

  const operation = createMemo(() => operationWork(props.root))
  const plotWidth = () => Math.max(200, width() - LABEL_WIDTH - 24)

  /** Where a time goes across the plot */
  const scale = createMemo(() => {
    const { work, fromUs, toUs } = operation()
    if (!compressed()) {
      const span = Math.max(1, toUs - fromUs)
      return { x: (us: number) => ((us - fromUs) / span) * plotWidth(), gaps: [] as number[] }
    }
    // busy spans: when some work was being handled, merged where they touch
    const spans = work
      .map((item) => [item.node.work.loop_us, item.node.work.loop_us + Math.max(1, item.node.work.duration_us)])
      .sort((a, b) => a[0] - b[0])
    const merged: number[][] = []
    for (const [from, to] of spans) {
      const last = merged[merged.length - 1]
      if (last && from <= last[1] + GAP_US) last[1] = Math.max(last[1], to)
      else merged.push([from, to])
    }
    merged[merged.length - 1][1] = Math.max(merged[merged.length - 1][1], toUs)
    const busy = merged.reduce((sum, [from, to]) => sum + (to - from), 0)
    const perUs = Math.max(0, plotWidth() - GAP_PX * (merged.length - 1)) / Math.max(1, busy)
    // each span starts after the ones before it and a fixed gap
    const starts: number[] = []
    let at = 0
    for (const [from, to] of merged) {
      starts.push(at)
      at += (to - from) * perUs + GAP_PX
    }
    const x = (us: number) => {
      let index = merged.findIndex(([, to]) => us <= to)
      if (index < 0) index = merged.length - 1
      const [from, to] = merged[index]
      if (us < from) return starts[index] - GAP_PX / 2
      return starts[index] + (Math.min(us, to) - from) * perUs
    }
    return { x, gaps: starts.slice(1).map((start) => start - GAP_PX / 2) }
  })

  const rows = () => operation().work
  const rowOf = (node: ReactionNode) => rows().findIndex((item) => item.node === node)
  const x = (us: number) => LABEL_WIDTH + scale().x(us)
  const y = (row: number) => AXIS_HEIGHT + row * ROW_HEIGHT

  const ticks = createMemo(() => {
    const { fromUs, toUs } = operation()
    const count = 6
    return Array.from({ length: count + 1 }, (_, i) => fromUs + ((toUs - fromUs) * i) / count)
  })

  return (
    <div class="waterfall-view" ref={container}>
      <div class="waterfall-options">
        <label>
          <input type="checkbox" checked={compressed()} onChange={(e) => setCompressed(e.currentTarget.checked)} />
          Draw quiet gaps longer than {GAP_US} µs narrow
        </label>
        <span class="note">
          {rows().length} pieces of work over {formatDuration(Math.round(operation().toUs - operation().fromUs))}
        </span>
      </div>
      <svg width={width()} height={AXIS_HEIGHT + rows().length * ROW_HEIGHT + 8}>
        <For each={ticks()}>
          {(us) => (
            <g>
              <line class="waterfall-grid" x1={x(us)} x2={x(us)} y1={AXIS_HEIGHT - 4} y2={y(rows().length)} />
              <text class="waterfall-axis" x={x(us)} y={14}>
                +{formatDuration(Math.round(us - operation().fromUs))}
              </text>
            </g>
          )}
        </For>
        <For each={scale().gaps}>
          {(gap) => <path class="waterfall-gap" d={`M${LABEL_WIDTH + gap - 3},${AXIS_HEIGHT} l3,4 l-3,4 l3,4`} />}
        </For>
        <For each={rows()}>
          {(item, index) => {
            const work = item.node.work
            const description = describeWork(item.node)
            const color = CATEGORIES[workCategory(work)].color
            const start = () => x(work.loop_us)
            const end = () => Math.max(start() + 2, x(work.loop_us + work.duration_us))
            const causeRow = () => (item.cause ? rowOf(item.cause) : -1)
            return (
              <g>
                <text class="waterfall-label" classList={{ unchanged: isUnchangedState(item.node) }} x={4 + item.depth * INDENT} y={y(index()) + 15}>
                  <tspan class="who">
                    {work.by !== null ? systemName(work.by) : item.depth === 0 ? rootSource(work) : 'Run loop'}{' '}
                  </tspan>
                  {[description.what, description.subject, description.after].filter((part) => part).join(' ')}
                </text>
                {/* from the cause's end to this one's start: the time it waited to be handled */}
                {causeRow() >= 0 && (
                  <path
                    class="waterfall-wait"
                    d={`M${x(item.cause!.work.loop_us + item.cause!.work.duration_us)},${y(causeRow()) + ROW_HEIGHT / 2} V${y(index()) + ROW_HEIGHT / 2} H${start()}`}
                  />
                )}
                <rect class="waterfall-bar" x={start()} y={y(index()) + 5} width={end() - start()} height={ROW_HEIGHT - 10} style={{ fill: color }}>
                  <title>{`${formatDuration(work.duration_us)}, queue ${work.queue_depth}`}</title>
                </rect>
                <For each={item.traces}>
                  {(trace) => (
                    <line
                      class="waterfall-trace"
                      x1={x(trace.loop_us)}
                      x2={x(trace.loop_us)}
                      y1={y(index()) + 3}
                      y2={y(index()) + ROW_HEIGHT - 3}
                      style={{ stroke: CATEGORIES[traceCategoryOf(trace)].color }}
                    >
                      <title>{traceType(trace)}</title>
                    </line>
                  )}
                </For>
              </g>
            )
          }}
        </For>
      </svg>
    </div>
  )
}
