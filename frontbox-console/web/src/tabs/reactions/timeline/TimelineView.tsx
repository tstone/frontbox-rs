import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from 'solid-js'
import { formatElapsed, playerLabel, shortName } from '../../../lib/format'
import type { ReactionNode } from '../../../lib/reactionIndex'
import { machine, systemName } from '../../../state/console'
import { reactionsLatestUs, reactionsVersion, routineSpans, tickSeries, type RoutineSpan } from '../../../state/reactions'
import type { TickBucket } from '../../../types/generated/TickBucket'
import type { TickLoopEntry } from '../../../types/generated/TickLoopEntry'
import { CATEGORIES, CategoryIcon, workCategory, type RowCategory } from '../categories'
import { describeWork, effectSummary, formatDuration, rootSource } from '../describe'
import type { RootRowData } from '../ReactionsTab'
import './TimelineView.css'

/** A label's height, which is also the height of the span of time a label stands for at the current zoom */
const LABEL_PX = 24
/** The most and fewest microseconds a pixel stands for */
const MIN_US_PER_PX = 1
const MAX_US_PER_PX = 2_000_000
/** Room left below now while following, in pixels */
const FOLLOW_MARGIN_PX = 48
/** Where the axis sits, as a share of the width: operations to its left, the tick loop to its right */
const AXIS_AT = 0.56
/** The strip at the left for routines and game dividers */
const GUTTER_PX = 180
/** How far a drag goes before it's a drag rather than a click */
const DRAG_PX = 4
/** A kind of operation is frequent when it happened at least this many times... */
const FREQUENT_MIN_COUNT = 10
/** ...at least this often, a second, over everything held */
const FREQUENT_MIN_PER_SECOND = 1
/** Operations further apart than this many label heights are in different bursts */
const BURST_GAP_LABELS = 2
/** How close to a mark, in pixels, the pointer has to be to point at it */
const MARK_HIT_PX = 4
/** Where per-kind choices of pinned and muted are kept for this viewer */
const KIND_CHOICES_KEY = 'frontbox.reactions.kinds'

type Props = {
  /** The rows of the list, newest first: each a root, or repeats of one */
  rows: () => RootRowData[]
  /** Opens the operation that `node` is the root of */
  onOpen: (node: ReactionNode) => void
}

/** An operation on the timeline: a row of the list, from its first occurrence to its last */
type Entry = {
  row: RootRowData
  startUs: number
  endUs: number
  latest: ReactionNode
  category: RowCategory
  /** What kind of thing it is, ignoring what it caused: work label, type, who, and subject */
  kind: string
  /** Its one line: what was done, by whom */
  text: string
}

/** Operations of kinds that aren't frequent with no quiet gap between them at the current zoom */
type Burst = { entries: Entry[]; startUs: number; endUs: number }

/** Something with a label: one operation, or a burst too tightly packed to show its operations */
type Item = { type: 'entry'; entry: Entry; atUs: number } | { type: 'burst'; burst: Burst; atUs: number }

/** The items in one span of time `LABEL_PX` tall at the current zoom, which share a label */
type Bin = { index: number; items: Item[] }

type KindChoice = 'pin' | 'mute'

/**
 * Time runs down a vertical line, newest at the bottom, on the run loop's clock (`loop_us`). Operations are marked to
 * the left of it, labelled; the tick loop is drawn to its right: how long ticks took, the queue, and when its members
 * changed. Routines and game changes are marked in the strip at the far left. The wheel zooms around the pointer,
 * dragging pans, and Follow keeps now in view.
 *
 * What's labelled:
 * - A burst (operations with no quiet gap between them) too packed to label each is one label, named for its least
 *   frequent operation. Zooming in opens it.
 * - A frequent kind of operation is labelled once in view; its other occurrences are bare marks. Hovering a label or
 *   mark marks every occurrence of its kind, and can pin a kind (always labelled) or mute it (never).
 * - Labels never overlap: time is cut into spans one label tall, counted from the run loop's start, and what falls in
 *   one span shares a label. As spans are fixed in time, panning doesn't regroup anything.
 */
export default function TimelineView(props: Props) {
  let container!: HTMLDivElement
  let canvas!: HTMLCanvasElement
  const [size, setSize] = createSignal({ width: 0, height: 0 })
  const [usPerPx, setUsPerPx] = createSignal(20_000)
  const [bottomUs, setBottomUs] = createSignal(0)
  const [follow, setFollow] = createSignal(true)
  const [pointerInside, setPointerInside] = createSignal(false)
  const [change, setChange] = createSignal<{ entry: Extract<TickLoopEntry, { kind: 'Changed' }>; y: number } | null>(null)
  const [choices, setChoices] = createSignal<Record<string, KindChoice>>(storedChoices())
  const [hovered, setHovered] = createSignal<{ kind: string; text: string; y: number; entry: Entry | null } | null>(null)

  const topUs = () => bottomUs() - size().height * usPerPx()
  const yOf = (us: number) => (us - topUs()) / usPerPx()
  const following = () => follow() && !pointerInside()
  const axisX = () => Math.round(size().width * AXIS_AT) + 0.5

  // now stays in view while following, unless the pointer is over the timeline, so what's under it stays put
  createEffect(
    on([reactionsVersion, following, usPerPx, size], () => {
      if (following()) setBottomUs(reactionsLatestUs() + FOLLOW_MARGIN_PX * usPerPx())
    }),
  )

  /** Every entry, by when it started */
  const entries = createMemo(() => {
    reactionsVersion()
    const all: Entry[] = props.rows().map((row) => {
      const latest = row.members[row.members.length - 1]
      const description = describeWork(latest)
      const who = latest.work.by === null ? rootSource(latest.work) : systemName(latest.work.by)
      return {
        row,
        startUs: row.first.work.loop_us,
        endUs: latest.work.loop_us + latest.work.duration_us,
        latest,
        category: workCategory(latest.work),
        kind: [latest.work.label, latest.work.type_name, latest.work.by, description.subject].join('|'),
        text: [latest.work.on_tick ? 'on a tick ·' : '', who, description.what, description.subject, description.after]
          .filter((part) => part)
          .join(' '),
      }
    })
    return all.sort((a, b) => a.startUs - b.startUs)
  })

  /** How many times each kind happened over everything held, counting each repeat */
  const kindCounts = createMemo(() => {
    const counts = new Map<string, number>()
    for (const entry of entries()) counts.set(entry.kind, (counts.get(entry.kind) ?? 0) + entry.row.members.length)
    return counts
  })
  const heldSeconds = () => {
    const all = entries()
    return all.length < 2 ? 1 : Math.max(1, (all[all.length - 1].startUs - all[0].startUs) / 1_000_000)
  }
  const isFrequent = (kind: string) => {
    const choice = choices()[kind]
    if (choice) return choice === 'mute'
    const count = kindCounts().get(kind) ?? 0
    return count >= FREQUENT_MIN_COUNT && count / heldSeconds() >= FREQUENT_MIN_PER_SECOND
  }
  const choose = (kind: string, choice: KindChoice | null) => {
    const next = { ...choices() }
    if (choice) next[kind] = choice
    else delete next[kind]
    setChoices(next)
    try {
      localStorage.setItem(KIND_CHOICES_KEY, JSON.stringify(next))
    } catch {
      // storage can be blocked; the choice lasts until the page is closed
    }
  }

  /**
   * Every burst at the current zoom, counted from the first held, so panning doesn't change them. Frequent kinds are
   * left out, as what happens all the time would join everything into one burst.
   */
  const bursts = createMemo(() => {
    const gapUs = BURST_GAP_LABELS * LABEL_PX * usPerPx()
    const out: Burst[] = []
    let current: Burst | null = null
    for (const entry of entries()) {
      if (isFrequent(entry.kind)) continue
      if (current && entry.startUs - current.endUs <= gapUs) {
        current.entries.push(entry)
        current.endUs = Math.max(current.endUs, entry.endUs)
      } else {
        current = { entries: [entry], startUs: entry.startUs, endUs: entry.endUs }
        out.push(current)
      }
    }
    return out
  })

  // the occurrence of each frequent kind that's labelled, kept while it's in view so labels don't jump while panning
  let labelledByKind = new Map<string, Entry>()

  /** What's labelled in view */
  const items = createMemo(() => {
    const from = topUs() - LABEL_PX * usPerPx()
    const to = bottomUs() + LABEL_PX * usPerPx()
    const out: Item[] = []
    const candidates = new Map<string, Entry[]>()
    for (const burst of bursts()) {
      if (burst.endUs < from || burst.startUs > to) continue
      const tall = (burst.endUs - burst.startUs) / usPerPx()
      if (burst.entries.length > 1 && tall < burst.entries.length * LABEL_PX) {
        out.push({ type: 'burst', burst, atUs: burst.startUs })
        continue
      }
      for (const entry of burst.entries) {
        if (entry.startUs >= from && entry.startUs <= to) out.push({ type: 'entry', entry, atUs: entry.startUs })
      }
    }
    // a frequent kind is labelled on an occurrence well inside the view, so the label shows in full
    const all = entries()
    const inside = [topUs() + LABEL_PX * usPerPx(), bottomUs() - LABEL_PX * usPerPx()]
    for (let i = firstAtOrAfter(all, inside[0]); i < all.length && all[i].startUs <= inside[1]; i++) {
      const entry = all[i]
      if (isFrequent(entry.kind)) candidates.set(entry.kind, [...(candidates.get(entry.kind) ?? []), entry])
    }
    // a frequent kind's label goes on an occurrence with room around it, newest first, so they spread out
    const binUs = LABEL_PX * usPerPx()
    const taken = new Set(out.map((item) => Math.floor(item.atUs / binUs)))
    const next = new Map<string, Entry>()
    for (const [kind, inView] of candidates) {
      // a muted kind is only ever marks
      if (choices()[kind] === 'mute') continue
      const kept = labelledByKind.get(kind)
      const free = (entry: Entry) => !taken.has(Math.floor(entry.startUs / binUs))
      const entry = kept && inView.includes(kept) && free(kept) ? kept : (inView.findLast(free) ?? inView[inView.length - 1])
      taken.add(Math.floor(entry.startUs / binUs))
      next.set(kind, entry)
      out.push({ type: 'entry', entry, atUs: entry.startUs })
    }
    labelledByKind = next
    return out
  })

  /** The spans with something labelled in them, kept as the same objects while their span is */
  let binCache = new Map<number, Bin>()
  const bins = createMemo(() => {
    const binUs = LABEL_PX * usPerPx()
    const next = new Map<number, Bin>()
    for (const item of items()) {
      const index = Math.floor(item.atUs / binUs)
      let bin = next.get(index)
      if (!bin) {
        bin = binCache.get(index) ?? { index, items: [] }
        bin.items = []
        next.set(index, bin)
      }
      bin.items.push(item)
    }
    binCache = next
    return [...next.values()]
  })

  /** Routines held, each in a lane beside the ones it overlaps */
  const routines = createMemo(() => {
    reactionsVersion()
    const laneEnds: number[] = []
    return routineSpans.map((span) => {
      const end = span.toUs ?? Number.MAX_SAFE_INTEGER
      let lane = laneEnds.findIndex((laneEnd) => laneEnd < span.fromUs)
      if (lane < 0) lane = laneEnds.length
      laneEnds[lane] = end
      return { span, lane }
    })
  })
  const laneCount = () => Math.max(1, ...routines().map((routine) => routine.lane + 1))

  /** Routine labels in view, leaving out any that would overlap the one above */
  const routineLabels = createMemo(() => {
    let lastY = -Infinity
    return routines()
      .map((routine) => ({ ...routine, y: Math.max(0, yOf(routine.span.fromUs)) }))
      .filter((routine) => {
        const endY = routine.span.toUs === null ? size().height : yOf(routine.span.toUs)
        if (endY < 0 || routine.y > size().height || routine.y < lastY + LABEL_PX) return false
        lastY = routine.y
        return true
      })
  })

  /** Where the game started, ended, or moved to another player or turn, from what records say the game was */
  const gameChanges = createMemo(() => {
    const out: { atUs: number; text: string }[] = []
    let last: string | null = null
    for (const entry of entries()) {
      const game = entry.latest.work.game
      const now = game ? `${game.player ?? ''}/${game.turn ?? ''}` : null
      if (now === last) continue
      const text = !game
        ? 'Game ended'
        : last === null
          ? 'Game started'
          : `${playerLabel(game.player)}, turn ${game.turn ?? '?'}`
      out.push({ atUs: entry.startUs, text })
      last = now
    }
    return out
  })

  /** Zooms by `factor`, keeping the time at `y` where it is */
  const zoom = (factor: number, y: number) => {
    const at = topUs() + y * usPerPx()
    const next = Math.min(MAX_US_PER_PX, Math.max(MIN_US_PER_PX, usPerPx() * factor))
    setFollow(false)
    setUsPerPx(next)
    setBottomUs(at + (size().height - y) * next)
  }

  /** Shows the span of time from `fromUs` to `toUs`, with some room around it */
  const fit = (fromUs: number, toUs: number) => {
    const height = Math.max(1, size().height)
    const span = Math.max(toUs - fromUs, 1)
    const next = Math.min(MAX_US_PER_PX, Math.max(MIN_US_PER_PX, (span / height) * 1.4))
    setFollow(false)
    setUsPerPx(next)
    setBottomUs((fromUs + toUs) / 2 + (height / 2) * next)
  }

  const fitAll = () => {
    const all = entries()
    const first = all[0]?.startUs ?? tickSeries[0]?.from_us ?? 0
    const last = Math.max(reactionsLatestUs(), all[all.length - 1]?.endUs ?? 0)
    fit(first, last)
  }

  onMount(() => {
    const observer = new ResizeObserver(() => setSize({ width: container.clientWidth, height: container.clientHeight }))
    observer.observe(container)
    onCleanup(() => observer.disconnect())

    // not passive, so the page doesn't scroll as well
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      zoom(Math.exp(e.deltaY * 0.0015), e.clientY - container.getBoundingClientRect().top)
    }
    container.addEventListener('wheel', onWheel, { passive: false })
    onCleanup(() => container.removeEventListener('wheel', onWheel))

    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof Element && e.target.closest('input, textarea')
      // not while an operation is open over it
      if (!container.checkVisibility() || typing || document.querySelector('.operation-modal')) return
      if (e.key === '+' || e.key === '=') zoom(1 / 1.5, size().height / 2)
      else if (e.key === '-') zoom(1.5, size().height / 2)
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    onCleanup(() => window.removeEventListener('keydown', onKey))
  })

  // hovering a label or a mark shows its kind; it stays a moment after, so the pointer can reach the pin and mute
  let unhover = 0
  const hoverKind = (entry: Entry, y: number, fromMark: boolean) => {
    clearTimeout(unhover)
    setHovered({ kind: entry.kind, text: entry.text, y, entry: fromMark ? entry : null })
  }
  const leaveKind = () => {
    clearTimeout(unhover)
    unhover = window.setTimeout(() => setHovered(null), 300)
  }
  onCleanup(() => clearTimeout(unhover))

  /** The operation whose mark is under the pointer, if it's over the axis */
  const markAt = (x: number, y: number): Entry | null => {
    if (Math.abs(x - axisX()) > 14) return null
    const at = topUs() + y * usPerPx()
    const all = entries()
    let best: Entry | null = null
    for (let i = firstAtOrAfter(all, at - MARK_HIT_PX * usPerPx()); i < all.length; i++) {
      const distance = Math.abs(yOf(all[i].startUs) - y)
      if (yOf(all[i].startUs) - y > MARK_HIT_PX) break
      if (distance <= MARK_HIT_PX && (!best || distance < Math.abs(yOf(best.startUs) - y))) best = all[i]
    }
    return best
  }

  // dragging pans; a press that doesn't move is left to whatever was pressed
  let drag: { y: number; bottomUs: number; moved: boolean } | null = null
  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0 || (e.target as Element).closest('.timeline-tooltip')) return
    drag = { y: e.clientY, bottomUs: bottomUs(), moved: false }
  }
  const onPointerMove = (e: PointerEvent) => {
    const bounds = container.getBoundingClientRect()
    if (!drag) {
      const mark = markAt(e.clientX - bounds.left, e.clientY - bounds.top)
      if (mark) hoverKind(mark, yOf(mark.startUs), true)
      else if (hovered()?.entry) leaveKind()
      return
    }
    const dy = e.clientY - drag.y
    if (!drag.moved && Math.abs(dy) < DRAG_PX) return
    if (!drag.moved) container.setPointerCapture(e.pointerId)
    drag.moved = true
    setFollow(false)
    setBottomUs(drag.bottomUs - dy * usPerPx())
  }
  const onPointerUp = (e: PointerEvent) => {
    if (drag?.moved) {
      container.releasePointerCapture(e.pointerId)
      // the click that ends a drag isn't one
      container.addEventListener('click', (click) => click.stopPropagation(), { capture: true, once: true })
    }
    drag = null
  }
  // a click on a bare mark opens it, as a click on a label does
  const onClick = (e: MouseEvent) => {
    if ((e.target as Element).closest('button, .timeline-tooltip')) return
    const bounds = container.getBoundingClientRect()
    const mark = markAt(e.clientX - bounds.left, e.clientY - bounds.top)
    if (mark) props.onOpen(mark.latest)
  }

  // the axis, the marks, and the tick loop are drawn on the canvas, once a frame at most
  let frame = 0
  createEffect(
    on([size, usPerPx, bottomUs, entries, reactionsVersion, hovered, () => machine.tick_loop.history], () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => draw())
    }),
  )
  onCleanup(() => cancelAnimationFrame(frame))

  const draw = () => {
    const { width, height } = size()
    const ratio = window.devicePixelRatio || 1
    if (canvas.width !== width * ratio || canvas.height !== height * ratio) {
      canvas.width = width * ratio
      canvas.height = height * ratio
    }
    const ctx = canvas.getContext('2d')!
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0)
    ctx.clearRect(0, 0, width, height)
    const style = getComputedStyle(container)
    const color = (variable: string) => style.getPropertyValue(variable.replace(/^var\((.*)\)$/, '$1')).trim()
    const x = axisX()

    drawStretches(ctx, x, width, color)
    drawGrid(ctx, x, width, color)
    drawStrip(ctx, x, width, height, color)
    drawRoutines(ctx, height, color)
    drawGameChanges(ctx, width, color)

    // the axis
    ctx.strokeStyle = color('--border')
    ctx.lineWidth = 2
    ctx.beginPath()
    ctx.moveTo(x, 0)
    ctx.lineTo(x, height)
    ctx.stroke()

    // a mark for each operation where it happened, with a bar for repeats spanning their time. The hovered kind's are
    // longer.
    const kind = hovered()?.kind
    const all = entries()
    for (let i = firstAtOrAfter(all, topUs() - usPerPx() * 4); i < all.length && all[i].startUs <= bottomUs(); i++) {
      const entry = all[i]
      const y = Math.round(yOf(entry.startUs)) + 0.5
      const marked = entry.kind === kind
      ctx.strokeStyle = color(CATEGORIES[entry.category].color)
      ctx.lineWidth = marked ? 3 : 2
      ctx.beginPath()
      ctx.moveTo(x - (marked ? 22 : 9), y)
      ctx.lineTo(x + (marked ? 10 : 5), y)
      ctx.stroke()
      if (entry.row.members.length > 1) {
        ctx.globalAlpha = 0.5
        ctx.fillStyle = ctx.strokeStyle
        ctx.fillRect(x - 6, y, 3, Math.max(1, yOf(entry.latest.work.loop_us) - y))
        ctx.globalAlpha = 1
      }
    }
  }

  /** Every other stretch of ticks with the same members is shaded, so changes stand out */
  const drawStretches = (ctx: CanvasRenderingContext2D, x: number, width: number, color: (v: string) => string) => {
    let shade = false
    for (const entry of [...machine.tick_loop.history].reverse()) {
      if (entry.kind !== 'Steady') continue
      shade = !shade
      if (!shade) continue
      const y0 = yOf(entry.from_us)
      const y1 = entry.to_us === null ? size().height : yOf(entry.to_us)
      ctx.fillStyle = color('--surface-hover')
      ctx.fillRect(x + 1, y0, width - x, y1 - y0)
    }
  }

  /** Lines across at round times, labelled */
  const drawGrid = (ctx: CanvasRenderingContext2D, x: number, width: number, color: (v: string) => string) => {
    const step = niceStep(usPerPx() * 90)
    ctx.font = '11px ui-monospace, Consolas, monospace'
    ctx.textBaseline = 'middle'
    // the run loop's clock starts at zero
    for (let t = Math.max(0, Math.ceil(topUs() / step) * step); t <= bottomUs(); t += step) {
      const y = Math.round(yOf(t)) + 0.5
      ctx.strokeStyle = color('--border')
      ctx.globalAlpha = 0.5
      ctx.lineWidth = 1
      ctx.beginPath()
      ctx.moveTo(GUTTER_PX, y)
      ctx.lineTo(width, y)
      ctx.stroke()
      ctx.globalAlpha = 1
      ctx.fillStyle = color('--muted')
      ctx.fillText(formatLoopTime(t, step), x + 8, y - 7)
    }
  }

  /** A bracket for each routine, from its start to its end, in lanes at the far left */
  const drawRoutines = (ctx: CanvasRenderingContext2D, height: number, color: (v: string) => string) => {
    for (const { span, lane } of routines()) {
      const y0 = yOf(span.fromUs)
      const y1 = span.toUs === null ? height : yOf(span.toUs)
      if (y1 < 0 || y0 > height) continue
      const x = 8 + lane * 8
      ctx.strokeStyle = color(span.ending === 'completed' || span.ending === null ? '--cat-system' : '--warn')
      ctx.lineWidth = 2
      ctx.beginPath()
      ctx.moveTo(x + 5, y0)
      ctx.lineTo(x, y0)
      ctx.lineTo(x, Math.max(y0 + 2, y1))
      if (span.toUs !== null) ctx.lineTo(x + 5, Math.max(y0 + 2, y1))
      ctx.stroke()
    }
  }

  /** A line across at each change in the game */
  const drawGameChanges = (ctx: CanvasRenderingContext2D, width: number, color: (v: string) => string) => {
    ctx.strokeStyle = color('--accent')
    ctx.lineWidth = 1
    for (const change of gameChanges()) {
      const y = Math.round(yOf(change.atUs)) + 0.5
      ctx.beginPath()
      ctx.moveTo(0, y)
      ctx.lineTo(width, y)
      ctx.stroke()
    }
  }

  /**
   * How long ticks took (the average filled, the most as a line) and the most messages waiting in the queue, along the
   * axis. Spans of ticks too short to see are drawn together.
   */
  const drawStrip = (
    ctx: CanvasRenderingContext2D,
    axis: number,
    width: number,
    height: number,
    color: (v: string) => string,
  ) => {
    const stripFrom = axis + 78
    const queueWidth = 44
    const stripTo = width - queueWidth - 16
    if (stripTo - stripFrom < 40) return
    const rows = stripRows(tickSeries, topUs(), usPerPx(), height)
    const maxDuration = Math.max(1, ...rows.map((row) => row.durationMaxUs))
    const maxQueue = Math.max(1, ...rows.map((row) => row.queueMax))
    const x = (us: number) => stripFrom + (us / maxDuration) * (stripTo - stripFrom)
    for (const row of rows) {
      const h = Math.max(1, row.y1 - row.y0)
      ctx.fillStyle = color('--series-1')
      ctx.globalAlpha = 0.25
      ctx.fillRect(stripFrom, row.y0, x(row.durationAvgUs) - stripFrom, h)
      ctx.globalAlpha = 1
      ctx.fillRect(x(row.durationMaxUs) - 1, row.y0, 2, h)
      if (row.queueMax > 0) {
        ctx.fillStyle = color('--series-2')
        ctx.fillRect(width - queueWidth - 6, row.y0, (row.queueMax / maxQueue) * queueWidth, h)
      }
    }
    ctx.fillStyle = color('--muted')
    ctx.font = '11px system-ui, sans-serif'
    ctx.textBaseline = 'top'
    ctx.fillText(`tick duration, up to ${formatDuration(maxDuration)}`, stripFrom, 6)
    ctx.fillText(`queue ≤ ${maxQueue}`, width - queueWidth - 6, 6)

    // changes to the tick loop's members
    for (const entry of machine.tick_loop.history) {
      if (entry.kind !== 'Changed') continue
      const y = Math.round(yOf(entry.at_us)) + 0.5
      if (y < 0 || y > height) continue
      ctx.strokeStyle = color(entry.left.length > 0 && entry.joined.length === 0 ? '--danger' : '--ok')
      ctx.lineWidth = 1
      ctx.setLineDash([4, 3])
      ctx.beginPath()
      ctx.moveTo(axis + 1, y)
      ctx.lineTo(width, y)
      ctx.stroke()
      ctx.setLineDash([])
    }
  }

  /** Changes to the tick loop's members in view, to hover or click */
  const changes = createMemo(() =>
    machine.tick_loop.history.filter(
      (entry): entry is Extract<TickLoopEntry, { kind: 'Changed' }> =>
        entry.kind === 'Changed' && yOf(entry.at_us) >= 0 && yOf(entry.at_us) <= size().height,
    ),
  )

  /** How many of the hovered kind are in view */
  const hoveredInView = () => {
    const kind = hovered()?.kind
    if (!kind) return 0
    return entries()
      .filter((entry) => entry.kind === kind && entry.startUs >= topUs() && entry.startUs <= bottomUs())
      .reduce((sum, entry) => sum + entry.row.members.length, 0)
  }

  return (
    <div class="timeline">
      <div class="timeline-controls">
        <button type="button" classList={{ on: follow() }} onClick={() => setFollow(true)} title="Keep now in view">
          Follow
        </button>
        <Show when={follow() && pointerInside()}>
          <span class="timeline-note">Paused while the pointer is over the timeline</span>
        </Show>
        <button type="button" onClick={fitAll} title="Show everything held">
          Fit
        </button>
        <button type="button" onClick={() => zoom(1 / 1.5, size().height / 2)} title="Zoom in (+)">
          +
        </button>
        <button type="button" onClick={() => zoom(1.5, size().height / 2)} title="Zoom out (−)">
          −
        </button>
        <span class="timeline-note">
          {formatDuration(Math.round(usPerPx() * LABEL_PX))} a label · wheel zooms, drag pans · time is the app's run loop
          clock
        </span>
      </div>
      <div
        class="timeline-body"
        ref={container}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onClick={onClick}
        onPointerEnter={() => setPointerInside(true)}
        onPointerLeave={() => {
          setPointerInside(false)
          leaveKind()
        }}
      >
        <canvas ref={canvas} class="timeline-canvas" />
        <div class="timeline-gutter" style={{ 'padding-left': `${12 + laneCount() * 8}px` }}>
          <For each={routineLabels()}>
            {(routine) => (
              <button
                type="button"
                class="timeline-routine"
                style={{ top: `${routine.y - 2}px` }}
                title={routineText(routine.span)}
                onClick={() => fit(routine.span.fromUs, routine.span.toUs ?? reactionsLatestUs())}
              >
                {routineText(routine.span)}
              </button>
            )}
          </For>
          <For each={gameChanges().filter((change) => yOf(change.atUs) >= 0 && yOf(change.atUs) <= size().height)}>
            {(change) => (
              <span class="timeline-game" style={{ top: `${yOf(change.atUs) - 16}px` }}>
                {change.text}
              </span>
            )}
          </For>
        </div>
        <div class="timeline-labels" style={{ left: `${GUTTER_PX}px`, width: `${axisX() - 12 - GUTTER_PX}px` }}>
          <For each={bins()}>
            {(bin) => (
              <BinLabel
                bin={bin}
                bins={bins}
                top={bin.index * LABEL_PX - topUs() / usPerPx()}
                kindCounts={kindCounts}
                onOpen={props.onOpen}
                onFit={fit}
                onHover={(entry, y) => hoverKind(entry, y, false)}
                onLeave={leaveKind}
              />
            )}
          </For>
        </div>
        <Show when={hovered()}>
          {(shown) => (
            <div
              class="timeline-tooltip"
              // below what it's about, or above it near the bottom
              style={{
                top: `${shown().y > size().height - 110 ? shown().y - 100 : shown().y + 12}px`,
                left: `${GUTTER_PX}px`,
              }}
              onPointerEnter={() => clearTimeout(unhover)}
              onPointerLeave={leaveKind}
            >
              <div class="text">{shown().text}</div>
              <div class="note">
                {hoveredInView()} in view, {kindCounts().get(shown().kind) ?? 0} held ·{' '}
                {choices()[shown().kind] === 'mute'
                  ? 'muted: marks only'
                  : isFrequent(shown().kind)
                    ? 'frequent: labelled once in view'
                    : 'always labelled'}
              </div>
              <div class="choices">
                <button
                  type="button"
                  classList={{ on: choices()[shown().kind] === 'pin' }}
                  onClick={() => choose(shown().kind, 'pin')}
                  title="Always label this kind"
                >
                  Pin
                </button>
                <button
                  type="button"
                  classList={{ on: choices()[shown().kind] === 'mute' }}
                  onClick={() => choose(shown().kind, 'mute')}
                  title="Never label this kind: only marks"
                >
                  Mute
                </button>
                <button
                  type="button"
                  classList={{ on: !choices()[shown().kind] }}
                  onClick={() => choose(shown().kind, null)}
                  title={`Label it once in view when it happens at least ${FREQUENT_MIN_PER_SECOND}/s`}
                >
                  Auto
                </button>
              </div>
            </div>
          )}
        </Show>
        <For each={changes()}>
          {(entry) => (
            <button
              type="button"
              class="timeline-change"
              style={{ top: `${yOf(entry.at_us) - 8}px` }}
              title={changeText(entry)}
              onClick={() => setChange(change()?.entry === entry ? null : { entry, y: yOf(entry.at_us) })}
            >
              {entry.joined.length > 0 && `+${entry.joined.length}`}
              {entry.left.length > 0 && ` −${entry.left.length}`}
            </button>
          )}
        </For>
        <Show when={change()}>
          {(shown) => (
            <div class="timeline-change-detail" style={{ top: `${shown().y + 10}px` }}>
              <strong>Tick loop at {formatElapsed(shown().entry.at_ms)}</strong>
              <For each={shown().entry.joined}>{(member) => <div class="joined">{memberText(member)}</div>}</For>
              <For each={shown().entry.left}>{(member) => <div class="left">{memberText(member)}</div>}</For>
            </div>
          )}
        </Show>
      </div>
    </div>
  )
}

/** The label for a span of time: one operation, one burst, or how many there are and of what kinds */
function BinLabel(props: {
  bin: Bin
  /** Bins in view, which `bin.items` is current with */
  bins: () => Bin[]
  top: number
  kindCounts: () => Map<string, number>
  onOpen: (node: ReactionNode) => void
  onFit: (fromUs: number, toUs: number) => void
  onHover: (entry: Entry, y: number) => void
  onLeave: () => void
}) {
  const items = createMemo(() => {
    props.bins()
    return [...props.bin.items]
  })
  const single = () => (items().length === 1 ? items()[0] : null)
  // the last of each, which a label being replaced can still read as it goes
  let lastEntry: Entry | null = null
  let lastBurst: Burst | null = null
  const entryItem = () => {
    const item = single()
    if (item?.type === 'entry') lastEntry = item.entry
    return item?.type === 'entry' ? item.entry : null
  }
  const burstItem = () => {
    const item = single()
    if (item?.type === 'burst') lastBurst = item.burst
    return item?.type === 'burst' ? item.burst : null
  }
  // what the label is for, by the root of its first operation: the label is drawn again only when this changes, as the
  // span it's for can hold something else as time passes
  const key = createMemo(() => {
    const entry = entryItem()
    if (entry) return `entry ${entry.row.first.work.id}`
    const burst = burstItem()
    return burst ? `burst ${burst.entries[0].row.first.work.id}` : null
  })
  const entriesOf = (item: Item) => (item.type === 'entry' ? [item.entry] : item.burst.entries)
  const all = () => items().flatMap(entriesOf)

  return (
    <div class="timeline-label" style={{ top: `${props.top}px`, height: `${LABEL_PX}px` }}>
      <Show
        when={key()}
        keyed
        fallback={
          <button
            type="button"
            class="timeline-cluster"
            title="Zoom to these"
            onClick={() =>
              props.onFit(Math.min(...all().map((entry) => entry.startUs)), Math.max(...all().map((entry) => entry.endUs)))
            }
          >
            <Pips entries={all()} />
            <span class="what">{count(all())} operations</span>
          </button>
        }
      >
        {(current) =>
          current.startsWith('entry') ? (
            <EntryLabel
              entry={entryItem() ?? lastEntry!}
              onOpen={props.onOpen}
              onHover={(y) => props.onHover(entryItem() ?? lastEntry!, y)}
              onLeave={props.onLeave}
              top={props.top}
            />
          ) : (
            <BurstLabel burst={burstItem() ?? lastBurst!} kindCounts={props.kindCounts} onFit={props.onFit} />
          )
        }
      </Show>
    </div>
  )
}

function EntryLabel(props: {
  entry: Entry
  top: number
  onOpen: (node: ReactionNode) => void
  onHover: (y: number) => void
  onLeave: () => void
}) {
  const node = () => props.entry.latest
  const repeats = () => props.entry.row.members.length
  return (
    <button
      type="button"
      class="timeline-entry"
      onClick={() => props.onOpen(node())}
      onPointerEnter={() => props.onHover(props.top + LABEL_PX / 2)}
      onPointerLeave={() => props.onLeave()}
    >
      <Show when={repeats() > 1}>
        <span class="repeats">({repeats()})</span>
      </Show>
      <span class="what">{props.entry.text}</span>
      <span class="summary">{effectSummary(node())}</span>
      <Show when={node().descendants > 0}>
        <span class="count" title="Work it caused, at any depth">
          +{node().descendants}
        </span>
      </Show>
      <CategoryIcon category={props.entry.category} />
    </button>
  )
}

/**
 * A burst too packed to label each operation, which zooms to it. It's named for the first switch change or console
 * command in it, as what likely set the rest off, or else its least frequent operation.
 */
function BurstLabel(props: { burst: Burst; kindCounts: () => Map<string, number>; onFit: (fromUs: number, toUs: number) => void }) {
  const rarest = () =>
    props.burst.entries.find((entry) => entry.category === 'switch' || entry.category === 'console') ??
    props.burst.entries.reduce((best, entry) =>
      (props.kindCounts().get(entry.kind) ?? 0) < (props.kindCounts().get(best.kind) ?? 0) ? entry : best,
    )
  return (
    <button
      type="button"
      class="timeline-burst"
      title="Zoom to this burst"
      onClick={() => props.onFit(props.burst.startUs, props.burst.endUs)}
    >
      <Pips entries={props.burst.entries} />
      <span class="what">{rarest().text}</span>
      <span class="count" title="Operations in the burst, not counting frequent ones, and how long it took">
        +{count(props.burst.entries) - 1} · {formatDuration(Math.round(props.burst.endUs - props.burst.startUs))}
      </span>
    </button>
  )
}

/** An icon for each kind of thing among `entries` */
function Pips(props: { entries: Entry[] }) {
  const categories = () => [...new Set(props.entries.map((entry) => entry.category))]
  return (
    <span class="pips">
      <For each={categories()}>{(category) => <CategoryIcon category={category} />}</For>
    </span>
  )
}

/** How many operations, counting repeats */
const count = (entries: Entry[]) => entries.reduce((sum, entry) => sum + entry.row.members.length, 0)

type StripRow = { y0: number; y1: number; durationAvgUs: number; durationMaxUs: number; queueMax: number }

/** The tick series in view as rows of at least a pixel, summing up spans that fall in the same pixel */
function stripRows(series: TickBucket[], topUs: number, usPerPx: number, height: number): StripRow[] {
  const rows: StripRow[] = []
  let current: (StripRow & { ticks: number; total: number }) | null = null
  for (let i = firstBucketAtOrAfter(series, topUs - 100_000); i < series.length; i++) {
    const bucket = series[i]
    const y0 = (bucket.from_us - topUs) / usPerPx
    if (y0 > height) break
    const y1 = (bucket.from_us + 100_000 - topUs) / usPerPx
    if (current && Math.floor(y0) <= current.y1) {
      current.y1 = Math.max(current.y1, y1)
      current.ticks += bucket.ticks
      current.total += bucket.duration_avg_us * bucket.ticks
      current.durationMaxUs = Math.max(current.durationMaxUs, bucket.duration_max_us)
      current.queueMax = Math.max(current.queueMax, bucket.queue_depth_max)
      current.durationAvgUs = current.total / current.ticks
      continue
    }
    current = {
      y0,
      y1,
      ticks: bucket.ticks,
      total: bucket.duration_avg_us * bucket.ticks,
      durationAvgUs: bucket.duration_avg_us,
      durationMaxUs: bucket.duration_max_us,
      queueMax: bucket.queue_depth_max,
    }
    rows.push(current)
  }
  return rows
}

/** The first entry starting at or after `us`, by binary search */
function firstAtOrAfter(entries: Entry[], us: number): number {
  let low = 0
  let high = entries.length
  while (low < high) {
    const mid = (low + high) >> 1
    if (entries[mid].startUs < us) low = mid + 1
    else high = mid
  }
  return low
}

function firstBucketAtOrAfter(series: TickBucket[], us: number): number {
  let low = 0
  let high = series.length
  while (low < high) {
    const mid = (low + high) >> 1
    if (series[mid].from_us < us) low = mid + 1
    else high = mid
  }
  return low
}

/** A round span of time at least `us` long: 1, 2, or 5 of a power of ten */
function niceStep(us: number): number {
  const power = 10 ** Math.floor(Math.log10(Math.max(us, 1)))
  for (const factor of [1, 2, 5, 10]) if (power * factor >= us) return power * factor
  return power * 10
}

/** A time on the run loop's clock, with as much precision as `step` needs */
function formatLoopTime(us: number, step: number): string {
  const ms = Math.floor(us / 1000)
  if (step >= 1000) return formatElapsed(ms)
  return `${formatElapsed(ms)}.${String(Math.round(us % 1000)).padStart(3, '0')}`
}

function routineText(span: RoutineSpan): string {
  const ending = span.ending ?? 'running'
  const halted = span.haltedBy !== null ? ` by ${systemName(span.haltedBy)}` : ''
  return `${shortName(span.routine)} · ${ending}${halted}`
}

function memberText(member: { system: number | null; effect: string }): string {
  return `${member.system === null ? 'Run loop' : systemName(member.system)}: ${member.effect}`
}

function changeText(entry: Extract<TickLoopEntry, { kind: 'Changed' }>): string {
  return [
    ...entry.joined.map((member) => `+ ${memberText(member)}`),
    ...entry.left.map((member) => `− ${memberText(member)}`),
  ].join('\n')
}

function storedChoices(): Record<string, KindChoice> {
  try {
    return JSON.parse(localStorage.getItem(KIND_CHOICES_KEY) ?? '{}')
  } catch {
    return {}
  }
}
