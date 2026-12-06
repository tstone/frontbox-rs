import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from 'solid-js'
import Chip from '../../../components/Chip'
import { ChevronsUpDown } from '../../../components/icons'
import { formatElapsed, playerLabel, shortName } from '../../../lib/format'
import type { ReactionNode } from '../../../lib/reactionIndex'
import { machine, systemName } from '../../../state/console'
import { reactionsLatestUs, reactionsVersion, routineSpans, tickSeries, type RoutineSpan } from '../../../state/reactions'
import type { TickBucket } from '../../../types/generated/TickBucket'
import type { TickLoopEntry } from '../../../types/generated/TickLoopEntry'
import { CATEGORIES, CategoryIcon, workCategory, type RowCategory } from '../categories'
import { describeWork, effectSummary, formatDuration, rootSource } from '../describe'
import { mergedCount } from '../merge'
import { parseReactionsHash, reactionsHash } from '../reactionsHash'
import type { RootRowData } from '../ReactionsTab'
import { sameItems } from '../WorkRow'
import './TimelineView.css'

/** A label's height, which is also the height of the span of time a label stands for at the current zoom */
const LABEL_PX = 24
/** The most and fewest microseconds a pixel stands for */
const MIN_US_PER_PX = 1
const MAX_US_PER_PX = 2_000_000
/** Room left below now while following, in pixels */
const FOLLOW_MARGIN_PX = 48
/** Right of the axis: the times, the tick loop's strip, and what changed in it */
const TIMES_PX = 76
const STRIP_PX = 150
const CHANGES_PX = 240
/** The strip at the left for routines' lanes and labels */
const ROUTINES_PX = 180
/** Beside it, for game dividers' labels */
const DIVIDERS_PX = 130
/** Where operations' labels start */
const GUTTER_PX = ROUTINES_PX + DIVIDERS_PX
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
/** How long a zoom to somewhere takes, from a small step to a long way */
const ZOOM_MIN_MS = 450
const ZOOM_MAX_MS = 900
/** How long labels take to move where the wheel splits or joins clusters */
const WHEEL_MORPH_MS = 180
/** A tick slower than this many times the typical tick in view stands out */
const SLOW_TICK_FACTOR = 2
/** Where per-kind choices of pinned and muted are kept for this viewer */
const KIND_CHOICES_KEY = 'frontbox.reactions.kinds'
/** The colors routine lanes take turns with */
const LANE_COLORS = ['--series-3', '--series-5', '--series-7', '--series-4']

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



type KindChoice = 'pin' | 'mute'

/** What's in view: microseconds a pixel, and the time at the bottom */
type View = { span: number; bottom: number }

/** A label in a layout: what's in it, the time it's for, and how far it's pushed down below that, in pixels */
type LayoutSlot = { items: Item[]; anchorUs: number; pushed: number }
type Layout = Map<string, LayoutSlot>

/** A label as drawn */
type Placement = { items: Item[]; y: number; opacity: number }

/** Labels moving from one layout to another, `progress` of the way. The indexes find the label holding an operation. */
type Morph = { from: Layout; to: Layout; fromIndex: Map<number, string>; toIndex: Map<number, string>; progress: number }

type Changed = Extract<TickLoopEntry, { kind: 'Changed' }>

/**
 * Time runs down a vertical line, newest at the bottom, on the run loop's clock (`loop_us`). Operations are marked to
 * the left of it, labelled; routines are bands behind them, and game changes lines across. The tick loop is drawn to
 * its right: how long ticks took, the queue, and when its members changed. The wheel zooms around the pointer,
 * dragging pans, and Follow keeps now in view. Zooming to something (Fit, + and −, a burst, a cluster, a routine) is
 * animated, so what opens up can be followed.
 *
 * What's labelled:
 * - A burst (operations with no quiet gap between them) too packed to label each is one label, drawn as a stack.
 *   Zooming in opens it into its operations.
 * - A frequent kind of operation is labelled once in view; its other occurrences are bare marks. Hovering a label or
 *   mark marks every occurrence of its kind, and can pin a kind (always labelled) or mute it (never).
 * - Labels never overlap: time is cut into spans one label tall, counted from the run loop's start, and what falls in
 *   one span shares a label, placed next to its mark.
 */
export default function TimelineView(props: Props) {
  let container!: HTMLDivElement
  let canvas!: HTMLCanvasElement
  const [size, setSize] = createSignal({ width: 0, height: 0 })
  const [usPerPx, setUsPerPx] = createSignal(20_000)
  const [bottomUs, setBottomUs] = createSignal(0)
  const [follow, setFollow] = createSignal(true)
  const [pointerInside, setPointerInside] = createSignal(false)
  const [change, setChange] = createSignal<{ entry: Changed; y: number } | null>(null)
  const [choices, setChoices] = createSignal<Record<string, KindChoice>>(storedChoices())
  const [hovered, setHovered] = createSignal<{ kind: string; text: string; y: number; entry: Entry | null } | null>(null)
  const [readout, setReadout] = createSignal<{ x: number; y: number; text: string[] } | null>(null)

  // the zoom under way, if one is (`animateTo`), which following leaves alone, and the labels moving with it
  let animation = 0
  let animating = false
  const [morph, setMorph] = createSignal<Morph | null>(null)

  const topUs = () => bottomUs() - size().height * usPerPx()
  const yOf = (us: number) => (us - topUs()) / usPerPx()
  const following = () => follow() && !pointerInside()
  const axisX = () => Math.round(Math.max(GUTTER_PX + 320, size().width - TIMES_PX - STRIP_PX - CHANGES_PX)) + 0.5
  const stripFrom = () => axisX() + TIMES_PX
  const stripTo = () => stripFrom() + STRIP_PX

  // now stays in view while following, unless the pointer is over the timeline, so what's under it stays put
  createEffect(
    on([reactionsVersion, following, usPerPx, size], () => {
      if (following() && !animating) setBottomUs(reactionsLatestUs() + FOLLOW_MARGIN_PX * usPerPx())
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
   * Every burst at the zoom `span` (µs a pixel), counted from the first held, so panning doesn't change them. Frequent
   * kinds are left out, as what happens all the time would join everything into one burst.
   */
  const burstsAt = (span: number): Burst[] => {
    const gapUs = BURST_GAP_LABELS * LABEL_PX * span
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
  }

  // the occurrence of each frequent kind that's labelled, kept while it's in view so labels don't jump while panning
  let labelledByKind = new Map<string, Entry>()

  /** What's labelled in `view`. `remember` keeps which occurrence of each frequent kind was labelled, for the view shown. */
  const itemsAt = (view: View, remember: boolean): Item[] => {
    const top = view.bottom - size().height * view.span
    const from = top - LABEL_PX * view.span
    const to = view.bottom + LABEL_PX * view.span
    const out: Item[] = []
    const candidates = new Map<string, Entry[]>()
    for (const burst of burstsAt(view.span)) {
      if (burst.endUs < from || burst.startUs > to) continue
      const tall = (burst.endUs - burst.startUs) / view.span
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
    const inside = [top + LABEL_PX * view.span, view.bottom - LABEL_PX * view.span]
    for (let i = firstAtOrAfter(all, inside[0]); i < all.length && all[i].startUs <= inside[1]; i++) {
      const entry = all[i]
      if (isFrequent(entry.kind)) candidates.set(entry.kind, [...(candidates.get(entry.kind) ?? []), entry])
    }
    // on an occurrence with room around it, newest first, so they spread out
    const binUs = LABEL_PX * view.span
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
    if (remember) labelledByKind = next
    return out
  }

  /**
   * Where each label goes in `view`, by what it's for. Items in the same span of time, one label tall and counted from
   * the run loop's start, share a label. A label sits centered on its first mark, or just below the label above when
   * that's nearer, which keeps it within a label's height of its mark. Each is kept as the time it's for and how far
   * it's pushed down, so it can be placed in any view, as an animation between two layouts needs.
   */
  const layoutAt = (view: View, items: Item[]): Layout => {
    const top = view.bottom - size().height * view.span
    const binUs = LABEL_PX * view.span
    const byBin = new Map<number, Item[]>()
    for (const item of items) {
      const index = Math.floor(item.atUs / binUs)
      byBin.set(index, [...(byBin.get(index) ?? []), item])
    }
    const out: Layout = new Map()
    let below = -Infinity
    for (const [, binItems] of [...byBin].sort((a, b) => a[0] - b[0])) {
      binItems.sort((a, b) => a.atUs - b.atUs)
      const natural = (binItems[0].atUs - top) / view.span - LABEL_PX / 2
      const y = Math.max(natural, below)
      below = y + LABEL_PX
      const key = binItems.length === 1 ? itemKey(binItems[0]) : `cluster ${itemKey(binItems[0])}`
      out.set(key, { items: binItems, anchorUs: binItems[0].atUs, pushed: y - natural })
    }
    return out
  }

  const currentView = (): View => ({ span: usPerPx(), bottom: bottomUs() })
  /** The labels as the view is now */
  const layout = createMemo(() => layoutAt(currentView(), itemsAt(currentView(), true)))

  /** Where a label from a layout goes in the view shown */
  const placeY = (slot: LayoutSlot) => yOf(slot.anchorUs) - LABEL_PX / 2 + slot.pushed

  /**
   * Where each label is drawn, and how solid. Between two layouts (`morph`), a label in both moves from where it was
   * to where it goes; one only in the new layout comes out of the label that held its operations, fading in; one only
   * in the old goes into the label that now holds them, fading out. All of them move with the axis as the view
   * changes, so a cluster opening is its members spreading out from it, and closing is them gathering back.
   */
  const placements = createMemo(() => {
    const out = new Map<string, Placement>()
    const current = morph()
    if (!current) {
      for (const [key, slot] of layout()) out.set(key, { items: slot.items, y: placeY(slot), opacity: 1 })
      return out
    }
    const e = current.progress
    const lerp = (a: number, b: number) => a + (b - a) * e
    for (const [key, slot] of current.to) {
      const before = current.from.get(key) ?? holder(current.from, current.fromIndex, slot)
      out.set(key, {
        items: slot.items,
        y: lerp(before ? placeY(before) : placeY(slot), placeY(slot)),
        opacity: current.from.has(key) ? 1 : e,
      })
    }
    for (const [key, slot] of current.from) {
      if (current.to.has(key)) continue
      const after = holder(current.to, current.toIndex, slot)
      out.set(key, { items: slot.items, y: lerp(placeY(slot), after ? placeY(after) : placeY(slot)), opacity: 1 - e })
    }
    return out
  })
  // the same keys keep their labels, which then move rather than being drawn again
  const slotKeys = createMemo(() => [...placements().keys()], undefined, { equals: sameItems })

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
  const laneX = (lane: number) => 10 + lane * 14
  const routineLanes = () => Math.max(0, ...routines().map((routine) => routine.lane + 1))

  /**
   * Routine labels in view, one above another: each at the top of its routine, or at the top of the view while any of
   * its routine is in view. A routine whose band is too short for its label, or whose label would overlap the one
   * above, joins that one, which then counts them.
   */
  const routineLabels = createMemo(() => {
    const labels: { routines: { span: RoutineSpan; lane: number }[]; y: number; fromUs: number; toUs: number }[] = []
    const inView = routines()
      .map((routine) => {
        const y0 = yOf(routine.span.fromUs)
        const y1 = routine.span.toUs === null ? size().height : yOf(routine.span.toUs)
        return { ...routine, y0, y1, y: Math.min(Math.max(y0, 0), y1 - LABEL_PX) }
      })
      .filter((routine) => routine.y1 >= 0 && routine.y0 <= size().height)
      .sort((a, b) => a.y - b.y)
    for (const routine of inView) {
      const last = labels[labels.length - 1]
      const toUs = routine.span.toUs ?? reactionsLatestUs()
      const short = routine.y1 - routine.y0 < LABEL_PX
      if (last && (routine.y < last.y + LABEL_PX || short)) {
        last.routines.push(routine)
        last.toUs = Math.max(last.toUs, toUs)
        continue
      }
      labels.push({ routines: [routine], y: Math.max(routine.y, 0), fromUs: routine.span.fromUs, toUs })
    }
    return labels
  })

  /**
   * Where the game started, ended, or moved to another player or turn, from what records say the game was, with how
   * much it matters: a game starting or ending most, then another player, then another turn
   */
  const gameChanges = createMemo(() => {
    const out: { atUs: number; text: string; rank: number }[] = []
    let last: { player: number | null; turn: number | null } | null = null
    for (const entry of entries()) {
      const game = entry.latest.work.game
      if (!game) {
        if (last) out.push({ atUs: entry.startUs, text: 'Game ended', rank: 0 })
        last = null
        continue
      }
      if (!last) out.push({ atUs: entry.startUs, text: 'Game started', rank: 0 })
      else if (last.player !== game.player) {
        out.push({ atUs: entry.startUs, text: `${playerLabel(game.player)}, turn ${game.turn ?? '?'}`, rank: 1 })
      } else if (last.turn !== game.turn) out.push({ atUs: entry.startUs, text: `Turn ${game.turn ?? '?'}`, rank: 2 })
      last = { player: game.player, turn: game.turn }
    }
    return out
  })

  /**
   * Game change labels in view. Changes in the same span of time, one label tall and counted from the run loop's start
   * as operations' labels are, share a label, which shows the one that matters most and counts the rest.
   */
  const dividerLabels = createMemo(() => {
    const binUs = LABEL_PX * usPerPx()
    const bins = new Map<number, { atUs: number; text: string; rank: number }[]>()
    for (const change of gameChanges()) {
      const y = yOf(change.atUs)
      if (y < -LABEL_PX || y > size().height + LABEL_PX) continue
      const index = Math.floor(change.atUs / binUs)
      bins.set(index, [...(bins.get(index) ?? []), change])
    }
    let below = -Infinity
    return [...bins]
      .sort((a, b) => a[0] - b[0])
      .map(([index, changes]) => {
        const shown = changes.reduce((best, change) => (change.rank < best.rank ? change : best))
        const y = Math.max(yOf(changes[0].atUs) - LABEL_PX, below)
        below = y + LABEL_PX
        return { key: index, shown, changes, y }
      })
  })

  // Zooming to somewhere eases there, through time in proportion and the zoom in steps that look even, while the
  // labels move from the layout they had to the one they'll have (`placements`). Longer the further it goes.
  const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches
  const show = (view: View) =>
    batch(() => {
      setUsPerPx(view.span)
      setBottomUs(view.bottom)
    })
  /** The zoom under way: where it goes */
  let running: View | null = null
  /** Ends the zoom under way, if one is, where it was going */
  const finishAnimation = () => {
    cancelAnimationFrame(animation)
    animating = false
    if (running) show(running)
    running = null
    setMorph(null)
  }
  onCleanup(() => cancelAnimationFrame(animation))

  /** Moves the labels from `from` to `to` over `ms`, changing the view from `fromView` to `toView` as it goes */
  const transition = (from: Layout, to: Layout, fromView: View, toView: View, ms: number) => {
    const height = size().height
    const center = (view: View) => view.bottom - (height * view.span) / 2
    setMorph({ from, to, fromIndex: indexLayout(from), toIndex: indexLayout(to), progress: 0 })
    running = toView
    animating = true
    const started = performance.now()
    const step = (now: number) => {
      const t = Math.min(1, (now - started) / ms)
      const eased = t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2
      const span = Math.exp(Math.log(fromView.span) + (Math.log(toView.span) - Math.log(fromView.span)) * eased)
      const middle = center(fromView) + (center(toView) - center(fromView)) * eased
      batch(() => {
        show({ span, bottom: middle + (height * span) / 2 })
        setMorph((current) => current && { ...current, progress: eased })
      })
      if (t < 1) animation = requestAnimationFrame(step)
      else finishAnimation()
    }
    animation = requestAnimationFrame(step)
  }

  const animateTo = (toUsPerPx: number, toBottomUs: number) => {
    finishAnimation()
    setFollow(false)
    const fromView = currentView()
    const toView = { span: toUsPerPx, bottom: toBottomUs }
    if (reducedMotion()) return show(toView)
    const height = Math.max(1, size().height)
    const distance =
      Math.abs(Math.log(toView.span / fromView.span)) +
      Math.abs(toView.bottom - fromView.bottom) / (height * Math.max(toView.span, fromView.span))
    const ms = Math.min(ZOOM_MAX_MS, ZOOM_MIN_MS + distance * 150)
    transition(new Map(layout()), layoutAt(toView, itemsAt(toView, false)), fromView, toView, ms)
  }
  const clampSpan = (us: number) => Math.min(MAX_US_PER_PX, Math.max(MIN_US_PER_PX, us))

  // Each jump to somewhere (a cluster, a burst, a routine, Fit) is an entry in the browser's history, so Back returns
  // to where it was. The view is kept in the URL (`reactionsHash`), so a reload or a link returns to it too. Zooming
  // with the wheel and dragging only keep the URL current.
  let historyIndex: number = history.state?.timelineIndex ?? 0
  let historyMax = historyIndex
  const [canBack, setCanBack] = createSignal(historyIndex > 0)
  const [canForward, setCanForward] = createSignal(false)
  const [note, setNote] = createSignal<string | null>(null)
  const viewHash = (view: View | 'follow') =>
    reactionsHash({
      ...parseReactionsHash(location.hash),
      view: view === 'follow' ? 'follow' : { centerUs: view.bottom - (size().height * view.span) / 2, usPerPx: view.span },
    })
  const recordView = (view: View | 'follow', push: boolean) => {
    if (!location.hash.startsWith('#reactions')) return
    if (push) {
      historyIndex += 1
      historyMax = historyIndex
      history.pushState({ timelineIndex: historyIndex }, '', viewHash(view))
    } else history.replaceState({ ...history.state, timelineIndex: historyIndex }, '', viewHash(view))
    setCanBack(historyIndex > 0)
    setCanForward(historyIndex < historyMax)
  }
  let recordTimer = 0
  /** Keeps the URL current once the view has settled, without a history entry */
  const recordSoon = () => {
    clearTimeout(recordTimer)
    recordTimer = window.setTimeout(() => recordView(currentView(), false), 300)
  }
  onCleanup(() => clearTimeout(recordTimer))
  /** Eases to a view as a history entry of its own, after the one it leaves */
  const jumpTo = (toUsPerPx: number, toBottomUs: number) => {
    clearTimeout(recordTimer)
    recordView(follow() ? 'follow' : running ?? currentView(), false)
    recordView({ span: toUsPerPx, bottom: toBottomUs }, true)
    animateTo(toUsPerPx, toBottomUs)
  }
  const viewOf = (hash: { centerUs: number; usPerPx: number }): View => ({
    span: hash.usPerPx,
    bottom: hash.centerUs + (size().height * hash.usPerPx) / 2,
  })
  const startFollowing = () => {
    finishAnimation()
    setFollow(true)
    recordView('follow', false)
  }
  // Back and Forward ease to the view they come to, playing a jump backwards
  const onPopState = () => {
    const { view } = parseReactionsHash(location.hash)
    if (!view) return
    historyIndex = history.state?.timelineIndex ?? 0
    setCanBack(historyIndex > 0)
    setCanForward(historyIndex < historyMax)
    if (view === 'follow') {
      finishAnimation()
      setFollow(true)
    } else {
      const target = viewOf(view)
      animateTo(target.span, target.bottom)
    }
  }
  window.addEventListener('popstate', onPopState)
  onCleanup(() => window.removeEventListener('popstate', onPopState))

  // a reload or link restores its view once the records it's about have arrived, if that time is still held
  let restored = false
  createEffect(
    on([size, entries], () => {
      if (restored || size().height === 0) return
      const { view } = parseReactionsHash(location.hash)
      if (!view || view === 'follow') {
        restored = true
        return
      }
      if (entries().length === 0) return
      restored = true
      const all = entries()
      if (view.centerUs >= all[0].startUs && view.centerUs <= reactionsLatestUs()) {
        setFollow(false)
        show(viewOf(view))
      } else {
        setNote("The time in the link isn't held any more, so this shows everything held")
        setTimeout(() => setNote(null), 5000)
        fitAll()
      }
    }),
  )

  /** Zooms by `factor`, keeping the time at `y` where it is; eased unless it's the wheel */
  const zoom = (factor: number, y: number, eased: boolean) => {
    const at = topUs() + y * usPerPx()
    const next = clampSpan(usPerPx() * factor)
    const nextBottom = at + (size().height - y) * next
    recordSoon()
    if (eased) return animateTo(next, nextBottom)
    finishAnimation()
    setFollow(false)
    // where the labels change, as a cluster splitting or joining, they move there briefly rather than jump
    const before = new Map(layout())
    show({ span: next, bottom: nextBottom })
    const after = layout()
    if (reducedMotion() || sameItems([...before.keys()], [...after.keys()])) return
    const view = currentView()
    transition(before, new Map(after), view, view, WHEEL_MORPH_MS)
  }

  /**
   * Shows the span of time from `fromUs` to `toUs`, with some room around it, zoomed in far enough for `labels` labels
   * to fit in it, as a burst needs to open
   */
  const fit = (fromUs: number, toUs: number, labels = 0) => {
    const height = Math.max(1, size().height)
    const span = Math.max(toUs - fromUs, 1)
    const next = clampSpan(Math.min((span / height) * 1.4, labels > 0 ? span / (labels * LABEL_PX * 1.25) : Infinity))
    jumpTo(next, (fromUs + toUs) / 2 + (height / 2) * next)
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
      zoom(Math.exp(e.deltaY * 0.0015), e.clientY - container.getBoundingClientRect().top, false)
    }
    container.addEventListener('wheel', onWheel, { passive: false })
    onCleanup(() => container.removeEventListener('wheel', onWheel))

    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof Element && e.target.closest('input, textarea')
      // not while an operation is open over it
      if (!container.checkVisibility() || typing || document.querySelector('.operation-modal')) return
      if (e.key === '+' || e.key === '=') zoom(1 / 2, size().height / 2, true)
      else if (e.key === '-') zoom(2, size().height / 2, true)
      else if ((e.altKey && e.key === 'ArrowLeft') || (e.key === 'Backspace' && !e.altKey)) history.back()
      else if (e.altKey && e.key === 'ArrowRight') history.forward()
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

  /** The tick loop at `y`, in words, for the readout */
  const tickReadout = (y: number): string[] | null => {
    const fromUs = topUs() + (y - 1) * usPerPx()
    const toUs = topUs() + (y + 1) * usPerPx()
    const buckets = tickSeries.slice(
      firstBucketAtOrAfter(tickSeries, fromUs - 100_000),
      firstBucketAtOrAfter(tickSeries, toUs) + 1,
    ).filter((bucket) => bucket.from_us + 100_000 > fromUs && bucket.from_us <= toUs)
    if (buckets.length === 0) return null
    const ticks = buckets.reduce((sum, bucket) => sum + bucket.ticks, 0)
    const spanUs = buckets.length * 100_000
    const avg = buckets.reduce((sum, bucket) => sum + bucket.duration_avg_us * bucket.ticks, 0) / Math.max(1, ticks)
    return [
      `${formatElapsed(Math.round(buckets[0].from_us / 1000))}, over ${formatDuration(spanUs)}`,
      `${((ticks * 1_000_000) / spanUs).toFixed(1)} ticks/s`,
      `ticks took ${formatDuration(Math.round(avg))} on average, ${formatDuration(Math.max(...buckets.map((b) => b.duration_max_us)))} at most`,
      `queue: at most ${Math.max(...buckets.map((b) => b.queue_depth_max))} waiting`,
    ]
  }

  // dragging pans; a press that doesn't move is left to whatever was pressed
  let drag: { y: number; bottomUs: number; moved: boolean } | null = null
  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0 || (e.target as Element).closest('.timeline-tooltip, .timeline-change-detail')) return
    drag = { y: e.clientY, bottomUs: bottomUs(), moved: false }
  }
  const onPointerMove = (e: PointerEvent) => {
    const bounds = container.getBoundingClientRect()
    const x = e.clientX - bounds.left
    const y = e.clientY - bounds.top
    if (!drag) {
      const mark = markAt(x, y)
      if (mark) hoverKind(mark, yOf(mark.startUs), true)
      else if (hovered()?.entry) leaveKind()
      const text = x >= stripFrom() && x <= stripTo() + 50 ? tickReadout(y) : null
      setReadout(text ? { x, y, text } : null)
      return
    }
    const dy = e.clientY - drag.y
    if (!drag.moved && Math.abs(dy) < DRAG_PX) return
    if (!drag.moved) container.setPointerCapture(e.pointerId)
    drag.moved = true
    finishAnimation()
    setFollow(false)
    setBottomUs(drag.bottomUs - dy * usPerPx())
    recordSoon()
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
    if ((e.target as Element).closest('button, .timeline-tooltip, .timeline-change-detail')) return
    const bounds = container.getBoundingClientRect()
    const mark = markAt(e.clientX - bounds.left, e.clientY - bounds.top)
    if (mark) props.onOpen(mark.latest)
  }

  // the axis, the marks, routines, and the tick loop are drawn on the canvas, once a frame at most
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

    // bottom to top, as `TimelineView.css` sets out
    drawGrid(ctx, x, width, color)
    drawRoutines(ctx, x, height, color)
    drawStrip(ctx, height, color)
    drawGameChanges(ctx, width, color)

    // the axis
    ctx.strokeStyle = color('--muted')
    ctx.lineWidth = 4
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
      ctx.moveTo(x - (marked ? 24 : 11), y)
      ctx.lineTo(x + (marked ? 10 : 6), y)
      ctx.stroke()
      if (entry.row.members.length > 1) {
        ctx.globalAlpha = 0.5
        ctx.fillStyle = ctx.strokeStyle
        ctx.fillRect(x - 8, y, 3, Math.max(1, yOf(entry.latest.work.loop_us) - y))
        ctx.globalAlpha = 1
      }
    }
  }

  /** Each routine as a tinted band behind what happened during it, with a solid bar in its lane at the left */
  const drawRoutines = (ctx: CanvasRenderingContext2D, x: number, height: number, color: (v: string) => string) => {
    for (const { span, lane } of routines()) {
      const y0 = yOf(span.fromUs)
      const y1 = span.toUs === null ? height : yOf(span.toUs)
      if (y1 < 0 || y0 > height) continue
      const tint = color(LANE_COLORS[lane % LANE_COLORS.length])
      const top = Math.max(-2, y0)
      const tall = Math.max(2, Math.min(height + 2, y1) - top)
      ctx.fillStyle = tint
      ctx.globalAlpha = 0.09
      ctx.fillRect(laneX(lane), top, x - laneX(lane), tall)
      ctx.globalAlpha = 1
      ctx.fillRect(laneX(lane), top, 5, tall)
    }
  }

  /** Lines across at round times, labelled right of the axis */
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

  /** A line across at each game change labelled */
  const drawGameChanges = (ctx: CanvasRenderingContext2D, width: number, color: (v: string) => string) => {
    // one line for each label, at the change it shows: solid for a game, thinner for another player, dashed for a turn
    ctx.strokeStyle = color('--accent')
    for (const label of dividerLabels()) {
      const y = Math.round(yOf(label.shown.atUs)) + 0.5
      ctx.lineWidth = label.shown.rank === 0 ? 2 : 1
      ctx.globalAlpha = label.shown.rank === 2 ? 0.5 : 1
      ctx.setLineDash(label.shown.rank === 2 ? [6, 4] : [])
      ctx.beginPath()
      ctx.moveTo(0, y)
      ctx.lineTo(width, y)
      ctx.stroke()
    }
    ctx.setLineDash([])
    ctx.globalAlpha = 1
  }

  /** Scales for the strip, from what's in view, for the heading to label */
  const [scales, setScales] = createSignal({ durationUs: 1, queue: 1, typicalUs: 0 })

  /**
   * How long ticks took and the queue, along the axis: the most a tick took in each span, as a faint trace, with the
   * typical tick in view as a line. A slow span (more than twice the typical) is a bar in the warning color, and the
   * queue only shows when something waited, so what stands out is what's unusual. Spans too short to see are drawn
   * together.
   */
  const drawStrip = (ctx: CanvasRenderingContext2D, height: number, color: (v: string) => string) => {
    const from = stripFrom()
    const queueFrom = stripTo() - 36
    const durationTo = queueFrom - 8
    const rows = stripRows(tickSeries, topUs(), usPerPx(), height)
    const sorted = rows.map((row) => row.durationMaxUs).sort((a, b) => a - b)
    const typical = sorted[Math.floor(sorted.length / 2)] ?? 0
    const maxDuration = Math.max(1, ...sorted)
    const maxQueue = Math.max(1, ...rows.map((row) => row.queueMax))
    setScales({ durationUs: maxDuration, queue: maxQueue, typicalUs: typical })
    const x = (us: number) => from + (us / maxDuration) * (durationTo - from)

    ctx.fillStyle = color('--surface')
    ctx.fillRect(from - 4, 0, stripTo() - from + 8, height)
    // the typical tick, as a line to measure against
    ctx.strokeStyle = color('--border')
    ctx.lineWidth = 1
    ctx.beginPath()
    ctx.moveTo(x(typical) + 0.5, 0)
    ctx.lineTo(x(typical) + 0.5, height)
    ctx.stroke()
    for (const row of rows) {
      const h = Math.max(1, row.y1 - row.y0)
      const slow = typical > 0 && row.durationMaxUs > typical * SLOW_TICK_FACTOR
      if (slow) {
        // a slow span as a bar, to stand out
        ctx.fillStyle = color('--warn')
        ctx.fillRect(from, row.y0, Math.max(1, x(row.durationMaxUs) - from), h)
      } else {
        // the rest as a faint line where they end, which steady ticks draw as a thin trace down the strip
        ctx.fillStyle = color('--muted')
        ctx.globalAlpha = 0.6
        ctx.fillRect(x(row.durationMaxUs) - 1, row.y0, 2, h)
        ctx.globalAlpha = 1
      }
      if (row.queueMax > 0) {
        ctx.fillStyle = color('--warn')
        ctx.fillRect(queueFrom, row.y0, Math.max(2, (row.queueMax / maxQueue) * 36), h)
      }
    }

    // changes to the tick loop's members, as lines across the strip
    for (const entry of machine.tick_loop.history) {
      if (entry.kind !== 'Changed') continue
      const y = Math.round(yOf(entry.at_us)) + 0.5
      if (y < 0 || y > height) continue
      ctx.strokeStyle = color(entry.joined.length > 0 ? '--ok' : '--danger')
      ctx.lineWidth = 1
      ctx.setLineDash([4, 3])
      ctx.beginPath()
      ctx.moveTo(from - 4, y)
      ctx.lineTo(stripTo() + 12, y)
      ctx.stroke()
      ctx.setLineDash([])
    }
  }

  /** Changes to the tick loop's members in view, labelled in words, leaving out any that would overlap */
  const changes = createMemo(() => {
    let below = -Infinity
    return machine.tick_loop.history
      .filter((entry): entry is Changed => entry.kind === 'Changed')
      .map((entry) => ({ entry, y: yOf(entry.at_us) }))
      .filter(({ y }) => y >= 0 && y <= size().height)
      .sort((a, b) => a.y - b.y)
      .filter(({ y }) => {
        if (y < below) return false
        below = y + 20
        return true
      })
  })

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
        <button type="button" disabled={!canBack()} onClick={() => history.back()} title="Back to the view before (Alt+←)">
          ‹
        </button>
        <button type="button" disabled={!canForward()} onClick={() => history.forward()} title="Forward (Alt+→)">
          ›
        </button>
        <button type="button" classList={{ on: follow() }} onClick={startFollowing} title="Keep now in view">
          Follow
        </button>
        <Show when={note()}>{(text) => <span class="timeline-note warn">{text()}</span>}</Show>
        <Show when={follow() && pointerInside()}>
          <span class="timeline-note">Paused while the pointer is over the timeline</span>
        </Show>
        <button type="button" onClick={fitAll} title="Show everything held">
          Fit
        </button>
        <button type="button" onClick={() => zoom(1 / 2, size().height / 2, true)} title="Zoom in (+)">
          +
        </button>
        <button type="button" onClick={() => zoom(2, size().height / 2, true)} title="Zoom out (−)">
          −
        </button>
        <span class="timeline-note">
          {formatDuration(Math.round(usPerPx() * LABEL_PX))} a label · wheel zooms, drag pans · time is the app's run loop
          clock
        </span>
      </div>
      <div
        class="timeline-body"
        // while labels move between layouts, clicks wait for them to settle
        classList={{ morphing: morph() !== null }}
        ref={container}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onClick={onClick}
        onPointerEnter={() => setPointerInside(true)}
        onPointerLeave={() => {
          setPointerInside(false)
          setReadout(null)
          leaveKind()
        }}
      >
        <canvas ref={canvas} class="timeline-canvas" />
        <div class="timeline-strip-heading" style={{ left: `${stripFrom() - 4}px`, width: `${STRIP_PX + 8}px` }}>
          <strong>Tick loop</strong>
          <span class="scale">
            <span title="How long the slowest tick took in each span of time">longest tick</span>
            <span class="mono">0 – {formatDuration(scales().durationUs)}</span>
          </span>
          <span class="scale">
            <span title="Messages waiting in the run loop's queue as a tick started">queue</span>
            <span class="mono">≤ {scales().queue}</span>
          </span>
        </div>
        <div class="timeline-gutter">
          <For each={routineLabels()}>
            {(label) => (
              <button
                type="button"
                class="timeline-routine"
                style={{
                  top: `${label.y}px`,
                  left: `${laneX(routineLanes()) + 4}px`,
                  'max-width': `${ROUTINES_PX - laneX(routineLanes()) - 8}px`,
                  'border-color': `var(${LANE_COLORS[label.routines[0].lane % LANE_COLORS.length]})`,
                }}
                title={`${label.routines.map((routine) => routineText(routine.span)).join('\n')}\nclick to zoom to ${label.routines.length > 1 ? 'them' : 'it'}`}
                onClick={() => fit(label.fromUs, label.toUs)}
              >
                <span class="text">{routineText(label.routines[0].span)}</span>
                <Show when={label.routines.length > 1}>
                  <Chip>+{label.routines.length - 1}</Chip>
                </Show>
              </button>
            )}
          </For>
        </div>
        <div class="timeline-dividers" style={{ left: `${ROUTINES_PX}px`, width: `${DIVIDERS_PX}px` }}>
          <For each={dividerLabels()}>
            {(label) => (
              <div class="timeline-divider" style={{ top: `${label.y}px` }}>
                <span class="text">{label.shown.text}</span>
                <Show when={label.changes.length > 1}>
                  <Chip>+{label.changes.length - 1}</Chip>
                  <div class="more">
                    <For each={label.changes}>{(change) => <div>{change.text}</div>}</For>
                  </div>
                </Show>
              </div>
            )}
          </For>
        </div>
        <div class="timeline-labels" style={{ left: `${GUTTER_PX}px`, width: `${axisX() - 14 - GUTTER_PX}px` }}>
          <For each={slotKeys()}>
            {(key) => (
              <SlotLabel
                key={key}
                placements={placements}
                kindCounts={kindCounts}
                onOpen={props.onOpen}
                onFit={fit}
                onHover={(entry, y) => hoverKind(entry, y, false)}
                onLeave={leaveKind}
              />
            )}
          </For>
        </div>
        <For each={changes()}>
          {({ entry, y }) => (
            <button
              type="button"
              class="timeline-change"
              style={{ top: `${y - 10}px`, left: `${stripTo() + 16}px`, 'max-width': `${CHANGES_PX - 24}px` }}
              title={changeText(entry)}
              onClick={() => setChange(change()?.entry === entry ? null : { entry, y })}
            >
              <span classList={{ joined: entry.joined.length > 0, left: entry.joined.length === 0 }}>
                {memberText((entry.joined[0] ?? entry.left[0])!, entry.joined.length > 0)}
              </span>
              <Show when={entry.joined.length + entry.left.length > 1}>
                <Chip>+{entry.joined.length + entry.left.length - 1}</Chip>
              </Show>
            </button>
          )}
        </For>
        <Show when={change()}>
          {(shown) => (
            <div
              class="timeline-change-detail"
              style={{ top: `${shown().y + 12}px`, left: `${Math.max(0, stripTo() - 200)}px` }}
            >
              <strong>The tick loop at {formatElapsed(shown().entry.at_ms)}</strong>
              <For each={shown().entry.joined}>{(member) => <div class="joined">{memberText(member, true)}</div>}</For>
              <For each={shown().entry.left}>{(member) => <div class="left">{memberText(member, false)}</div>}</For>
            </div>
          )}
        </Show>
        <Show when={readout()}>
          {(shown) => (
            <div
              class="timeline-readout"
              style={{
                top: `${Math.min(shown().y + 14, size().height - 90)}px`,
                // beside the strip, clear of the labels
                left: `${Math.min(stripTo() + 8, size().width - 280)}px`,
              }}
            >
              <For each={shown().text}>{(line, i) => (i() === 0 ? <strong>{line}</strong> : <div>{line}</div>)}</For>
            </div>
          )}
        </Show>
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
      </div>
    </div>
  )
}

/** A label: one operation, a burst drawn as a stack, or a cluster of several sharing a span of time */
function SlotLabel(props: {
  key: string
  placements: () => Map<string, Placement>
  kindCounts: () => Map<string, number>
  onOpen: (node: ReactionNode) => void
  onFit: (fromUs: number, toUs: number, labels?: number) => void
  onHover: (entry: Entry, y: number) => void
  onLeave: () => void
}) {
  // the last there was, which a label going away can still read as it goes
  let last: Placement = { items: [], y: 0, opacity: 0 }
  const slot = () => {
    const current = props.placements().get(props.key)
    if (current) last = current
    return last
  }
  const all = () => slot().items.flatMap((item) => (item.type === 'entry' ? [item.entry] : item.burst.entries))
  const first = () => slot().items[0]

  return (
    <div class="timeline-label" style={{ top: `${slot().y}px`, height: `${LABEL_PX}px`, opacity: slot().opacity }}>
      <Show when={!props.key.startsWith('cluster')} fallback={<ClusterLabel entries={all()} onFit={props.onFit} />}>
        <Show
          when={first()?.type === 'entry'}
          fallback={
            <BurstLabel
              burst={(first() as Extract<Item, { type: 'burst' }>).burst}
              kindCounts={props.kindCounts}
              onFit={props.onFit}
            />
          }
        >
          <EntryLabel
            entry={(first() as Extract<Item, { type: 'entry' }>).entry}
            onOpen={props.onOpen}
            onHover={() => props.onHover((first() as Extract<Item, { type: 'entry' }>).entry, slot().y + LABEL_PX / 2)}
            onLeave={props.onLeave}
          />
        </Show>
      </Show>
    </div>
  )
}

function EntryLabel(props: { entry: Entry; onOpen: (node: ReactionNode) => void; onHover: () => void; onLeave: () => void }) {
  const node = () => props.entry.latest
  const repeats = () => props.entry.row.members.length
  const actions = () => mergedCount(node())
  return (
    <button
      type="button"
      class="timeline-entry"
      onClick={() => props.onOpen(node())}
      onPointerEnter={() => props.onHover()}
      onPointerLeave={() => props.onLeave()}
    >
      <Show when={repeats() > 1}>
        <Chip title={`Happened ${repeats()} times in a row`}>×{repeats()}</Chip>
      </Show>
      <span class="what">{props.entry.text}</span>
      <span class="summary">{effectSummary(node())}</span>
      <Show when={actions() > 0}>
        <Chip title="What it caused, at any depth">{actions()}</Chip>
      </Show>
      <CategoryIcon category={props.entry.category} />
    </button>
  )
}

/**
 * A burst too packed to label each operation, drawn as a stack of cards, which zooms to it and opens. It's named for
 * the first switch change or console command in it, as what likely set the rest off, or else its least frequent
 * operation.
 */
function BurstLabel(props: {
  burst: Burst
  kindCounts: () => Map<string, number>
  onFit: (fromUs: number, toUs: number, labels?: number) => void
}) {
  const title = () =>
    props.burst.entries.find((entry) => entry.category === 'switch' || entry.category === 'console') ??
    props.burst.entries.reduce((best, entry) =>
      (props.kindCounts().get(entry.kind) ?? 0) < (props.kindCounts().get(best.kind) ?? 0) ? entry : best,
    )
  return (
    <button
      type="button"
      class="timeline-burst"
      title={`${count(props.burst.entries)} operations over ${formatDuration(Math.round(props.burst.endUs - props.burst.startUs))}, not counting frequent ones · click to open`}
      onClick={() => props.onFit(props.burst.startUs, props.burst.endUs, props.burst.entries.length)}
    >
      <Chip>{count(props.burst.entries)}</Chip>
      <span class="what">{title().text}</span>
      <span class="others">and more</span>
      <Pips entries={props.burst.entries} />
      <ChevronsUpDown size={14} aria-hidden="true" />
    </button>
  )
}

/** Several labels' worth sharing a span of time, which zooms to them */
function ClusterLabel(props: { entries: Entry[]; onFit: (fromUs: number, toUs: number) => void }) {
  return (
    <button
      type="button"
      class="timeline-cluster"
      title="Zoom to these"
      onClick={() =>
        props.onFit(
          Math.min(...props.entries.map((entry) => entry.startUs)),
          Math.max(...props.entries.map((entry) => entry.endUs)),
        )
      }
    >
      <Chip>{count(props.entries)}</Chip>
      <span class="what">operations close together</span>
      <Pips entries={props.entries} />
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

/** The label in a layout holding each operation, by its root's id */
function indexLayout(layout: Layout): Map<number, string> {
  const index = new Map<number, string>()
  for (const [key, slot] of layout) {
    for (const item of slot.items) {
      const entries = item.type === 'entry' ? [item.entry] : item.burst.entries
      for (const entry of entries) index.set(entry.row.first.work.id, key)
    }
  }
  return index
}

/** The label in `layout` holding the first operation of `slot`, if one does */
function holder(layout: Layout, index: Map<number, string>, slot: LayoutSlot): LayoutSlot | undefined {
  const first = slot.items[0]
  const entry = first.type === 'entry' ? first.entry : first.burst.entries[0]
  const key = index.get(entry.row.first.work.id)
  return key === undefined ? undefined : layout.get(key)
}

/** What a label is for: the root of its operation, or of a burst's first */
function itemKey(item: Item): string {
  return item.type === 'entry' ? `entry ${item.entry.row.first.work.id}` : `burst ${item.burst.entries[0].row.first.work.id}`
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

/** A member joining or leaving, in words: "+ SceneSystem started setting LEDs" */
function memberText(member: { system: number | null; effect: string }, joined: boolean): string {
  const who = member.system === null ? 'The run loop' : systemName(member.system)
  return joined ? `+ ${who} started: ${member.effect}` : `− ${who} stopped: ${member.effect}`
}

function changeText(entry: Changed): string {
  return [...entry.joined.map((member) => memberText(member, true)), ...entry.left.map((member) => memberText(member, false))].join(
    '\n',
  )
}

function storedChoices(): Record<string, KindChoice> {
  try {
    return JSON.parse(localStorage.getItem(KIND_CHOICES_KEY) ?? '{}')
  } catch {
    return {}
  }
}
