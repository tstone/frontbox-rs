import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, untrack } from 'solid-js'
import FilterList, { type FilterOption } from '../../components/FilterList'
import { ChevronUp } from '../../components/icons'
import { playerLabel } from '../../lib/format'
import { rootOf, type ReactionNode } from '../../lib/reactionIndex'
import { machine } from '../../state/console'
import { aroundReactionsUpdate, reactions, reactionsVersion } from '../../state/reactions'
import { changedNothing, describeWork, effectSummary, rootKind, signature } from './describe'
import WorkRow, { sameItems, type TreeControls } from './WorkRow'
import TickLoopPanel from './TickLoopPanel'
import TimelineView from './timeline/TimelineView'
import { parseReactionsHash, reactionsHash } from './reactionsHash'
import OperationModal from './operation/OperationModal'
import { CategoryIcon, type RowCategory } from './categories'
import './ReactionsTab.css'

/** How long work jumped to stays marked */
const HIGHLIGHT_MS = 2000

/** The icon each of `rootKind`'s kinds is marked with in the filter */
const ROOT_KIND_CATEGORIES: Record<string, RowCategory> = {
  'On a tick': 'tick',
  Timers: 'timer',
  Switches: 'switch',
  Console: 'console',
}

const playerKey = (node: ReactionNode) => String(node.work.game?.player ?? 'none')

/**
 * What happened, one root at a time: something from outside the app's systems (a switch change, a console command, a
 * timer firing), or something a system did on a tick that changed something, and everything it caused in turn, by the
 * systems that did it. Roots that repeat the one before them are one row. Ticks themselves are summed up above the list
 * (`TickLoopPanel`).
 */
export default function ReactionsTab() {
  // filters hold what's hidden, so values that show up later are visible by default
  const [hiddenKinds, setHiddenKinds] = createSignal<string[]>([])
  const [hiddenPlayers, setHiddenPlayers] = createSignal<string[]>([])
  const [showUneventful, setShowUneventful] = createSignal(false)
  // the timeline, or the list it started as, remembered for this viewer
  const [mainView, setMainView] = createSignal<MainView>(storedMainView())
  const chooseView = (view: MainView) => {
    setMainView(view)
    try {
      localStorage.setItem(MAIN_VIEW_KEY, view)
    } catch {
      // storage can be blocked; the choice just isn't remembered
    }
  }

  // the operation shown large, named in the URL (`#reactions/op/{root id}`) so it can be linked to and reloaded
  const [opened, setOpened] = createSignal<ReactionNode | null>(null)
  const openOperation = (node: ReactionNode) => {
    const root = rootOf(node)
    // its own history entry, beside the timeline's view, which Back closes
    const hash = reactionsHash({ ...parseReactionsHash(location.hash), op: root.work.id })
    history.pushState({ ...history.state, openedOperation: true }, '', hash)
    setOpened(root)
  }
  const closeOperation = () => {
    setOpened(null)
    if (parseReactionsHash(location.hash).op === null) return
    // back to the entry it was opened from, so Back doesn't open it again; a link followed straight to it has none
    if (history.state?.openedOperation) history.back()
    else history.replaceState(history.state, '', reactionsHash({ ...parseReactionsHash(location.hash), op: null }))
  }
  const followHash = () => {
    const op = parseReactionsHash(location.hash).op
    if (op === null) return setOpened(null)
    const node = reactions.get(op)
    setOpened(node ? rootOf(node) : null)
  }
  followHash()
  window.addEventListener('hashchange', followHash)
  onCleanup(() => window.removeEventListener('hashchange', followHash))
  // a link followed before the records arrived opens once they have
  createEffect(
    on(reactionsVersion, () => {
      if (!opened() && parseReactionsHash(location.hash).op !== null) followHash()
    }),
  )
  const toggle = (list: string[], value: string, visible: boolean) =>
    visible ? list.filter((v) => v !== value) : [...list, value]

  // what's open, by work id, kept here so it survives rows being drawn again
  const [expanded, setExpanded] = createSignal<ReadonlySet<number>>(new Set())
  const [highlighted, setHighlighted] = createSignal<number | null>(null)
  // a root jumped to, which the row of repeats holding it shows
  const [requested, setRequested] = createSignal<ReactionNode | null>(null)
  const setOpen = (id: number, open: boolean) =>
    setExpanded((ids) => {
      if (ids.has(id) === open) return ids
      const next = new Set(ids)
      if (open) next.add(id)
      else next.delete(id)
      return next
    })

  const controls: TreeControls = {
    isOpen: (id) => expanded().has(id),
    setOpen,
    highlighted,
    reveal: (id) => {
      const node = reactions.get(id)
      if (!node) return
      setExpanded((ids) => {
        const next = new Set(ids)
        for (let parent = node.parent; parent?.parent; parent = parent.parent) next.add(parent.work.id)
        return next
      })
      setRequested(rootOf(node))
      setRequested(null)
      setHighlighted(id)
      setTimeout(() => setHighlighted((current) => (current === id ? null : current)), HIGHLIGHT_MS)
      // once the rows it's under have opened. Not smoothly: keeping rows in place as records arrive would stop it.
      requestAnimationFrame(() =>
        document.querySelector(`.reactions-list [data-work="${id}"]`)?.scrollIntoView({ block: 'center' }),
      )
    },
  }

  /** Every root, oldest first, with what it's filtered by */
  const roots = createMemo(() => {
    reactionsVersion()
    return reactions.roots.map((node) => ({
      node,
      kind: rootKind(node),
      uneventful: changedNothing(node),
    }))
  })

  // counted from the roots the toggle shows, so the counts match the list
  const shown = createMemo(() => (showUneventful() ? roots() : roots().filter((root) => !root.uneventful)))
  const kindOptions = createMemo(() => countOptions(shown().map((root) => [root.kind, root.kind])))
  const playerOptions = createMemo(() =>
    countOptions(shown().map((root) => [playerKey(root.node), playerLabel(root.node.work.game?.player ?? null)])),
  )

  /** The roots shown, oldest first */
  const visible = createMemo(() => {
    const kinds = hiddenKinds()
    const players = hiddenPlayers()
    return shown()
      .filter((root) => !kinds.includes(root.kind) && !players.includes(playerKey(root.node)))
      .map((root) => root.node)
  })

  // Repeats in a row are one row, newest first, as in Events. A row is kept by its oldest root, so it stays the same
  // object, and keeps its place in the page, as more repeats join it.
  let rowsByFirst = new Map<ReactionNode, RootRowData>()
  const rows = createMemo(() => {
    const next = new Map<ReactionNode, RootRowData>()
    const out: RootRowData[] = []
    let run: ReactionNode[] = []
    let runSignature = ''
    const close = () => {
      if (run.length === 0) return
      const row = rowsByFirst.get(run[0]) ?? { first: run[0], members: run, signature: runSignature, tag: null }
      if (!sameItems(row.members, run)) row.members = run
      row.signature = runSignature
      next.set(run[0], row)
      out.push(row)
    }
    for (const node of visible()) {
      const nodeSignature = signature(node)
      if (run.length > 0 && nodeSignature === runSignature) run.push(node)
      else {
        close()
        run = [node]
        runSignature = nodeSignature
      }
    }
    close()
    rowsByFirst = next
    // rows beside each other always differ in what they are or caused; when they'd read the same, a tag says so
    const lines = out.map((row) => rowLine(row.members[row.members.length - 1]))
    out.forEach((row, i) => {
      const alike = (j: number) => j >= 0 && j < out.length && lines[j] === lines[i] && out[j].signature !== row.signature
      row.tag = alike(i - 1) || alike(i + 1) ? shortHash(row.signature) : null
    })
    return out.reverse()
  })

  // New roots arrive at the top. While something is open, the pointer is over the list, or it's scrolled down, what's
  // at the top of the view or under the pointer stays where it is, rather than moving down under it.
  let list: HTMLDivElement | undefined
  let pointer: { x: number; y: number } | null = null
  let scrollCarry = 0
  const [scrolled, setScrolled] = createSignal(false)
  onCleanup(
    aroundReactionsUpdate(() => {
      if (!list || !list.checkVisibility()) return () => {}
      const following = list.scrollTop === 0 && pointer === null && list.querySelector('.work-row.open') === null
      if (following) return () => {}
      const anchor = anchorRow(list, pointer)
      if (!anchor) return () => {}
      const before = anchor.getBoundingClientRect().top
      return () => {
        if (!list || !anchor.isConnected) return
        const moved = anchor.getBoundingClientRect().top - before
        if (moved === 0) return
        // the browser rounds the scroll position, so what's left over is carried, rather than adding up to a drift
        const wanted = list.scrollTop + moved + scrollCarry
        list.scrollTop = wanted
        scrollCarry = wanted - list.scrollTop
      }
    }),
  )

  return (
    <div class="reactions-tab">
      <div class="reactions-main">
        <TickLoopPanel open={mainView() === 'list'} />
        <Show when={mainView() === 'timeline'}>
          <TimelineView rows={rows} onOpen={openOperation} />
        </Show>
        <Show when={mainView() === 'list'}>
          <div
            class="reactions-list pane"
            ref={list}
            onPointerMove={(e) => (pointer = { x: e.clientX, y: e.clientY })}
            onPointerLeave={() => (pointer = null)}
            onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 0)}
          >
            <div class="to-newest-bar">
              <Show when={scrolled()}>
                <button type="button" class="to-newest" onClick={() => list?.scrollTo({ top: 0 })}>
                  <ChevronUp size={14} />
                  Newest
                </button>
              </Show>
            </div>
            <Show
              when={rows().length > 0}
              fallback={
                <p class="empty">
                  {roots().length === 0
                    ? 'Nothing has happened yet.'
                    : shown().length === 0
                      ? "Nothing has changed anything yet. Show what caused nothing to see what's happened."
                      : 'Everything is filtered out.'}
                </p>
              }
            >
              <ol>
                <For each={rows()}>{(row) => <RootRow row={row} rows={rows} requested={requested} controls={controls} />}</For>
              </ol>
            </Show>
          </div>
        </Show>
      </div>
      <Show when={opened()}>{(root) => <OperationModal root={root()} onClose={closeOperation} />}</Show>

      <aside class="reactions-sidebar pane">
        <div class="reactions-view-choice" role="group" aria-label="View">
          <button type="button" classList={{ on: mainView() === 'timeline' }} onClick={() => chooseView('timeline')}>
            Timeline
          </button>
          <button type="button" classList={{ on: mainView() === 'list' }} onClick={() => chooseView('list')}>
            List
          </button>
        </div>
        <section class="game-status">
          <h3 class="pane-title">Game</h3>
          <Show when={machine.game} fallback={<p class="empty">No game in progress</p>}>
            {(game) => (
              <p>
                In progress
                <Show when={game().player !== null}>
                  {' · '}
                  {playerLabel(game().player)}
                  {game().turn !== null && `, turn ${game().turn}`}
                </Show>
              </p>
            )}
          </Show>
        </section>
        <label
          class="reactions-option"
          title="Switch changes no system reacted to, timers that changed nothing, ticks where a system only set a state to the value it had, and the like"
        >
          <input type="checkbox" checked={showUneventful()} onChange={(e) => setShowUneventful(e.currentTarget.checked)} />
          Show what caused nothing
        </label>
        <FilterList
          title="Started by"
          options={kindOptions()}
          icon={(kind) => <CategoryIcon category={ROOT_KIND_CATEGORIES[kind] ?? 'other'} />}
          isChecked={(kind) => !hiddenKinds().includes(kind)}
          onChange={(kind, checked) => setHiddenKinds((hidden) => toggle(hidden, kind, checked))}
        />
        <FilterList
          title="Player"
          options={playerOptions()}
          isChecked={(player) => !hiddenPlayers().includes(player)}
          onChange={(player, checked) => setHiddenPlayers((hidden) => toggle(hidden, player, checked))}
        />
      </aside>
    </div>
  )
}

type MainView = 'timeline' | 'list'

const MAIN_VIEW_KEY = 'frontbox.reactions.view'

function storedMainView(): MainView {
  try {
    return localStorage.getItem(MAIN_VIEW_KEY) === 'list' ? 'list' : 'timeline'
  } catch {
    return 'timeline'
  }
}

/** Roots in a row that repeat one another (see `signature`), shown as one row */
export type RootRowData = {
  /** The oldest, which the row is kept by */
  first: ReactionNode
  /** Oldest first. Replaced, not changed, when more join. */
  members: ReactionNode[]
  /** What they all are and caused (see `signature`) */
  signature: string
  /** Set when a row beside it has the same summary, to tell them apart */
  tag: string | null
}

/**
 * A row of the root list: one root, or repeats of it. Closed, it shows the latest. Opened, it keeps showing the one it
 * showed then, or the one chosen from the list of when each happened, so the tree isn't swapped while it's looked at.
 */
function RootRow(props: {
  row: RootRowData
  /** The rows, which `row.members` is current with */
  rows: () => RootRowData[]
  requested: () => ReactionNode | null
  controls: TreeControls
}) {
  const key = props.row.first.work.id
  const members = createMemo(() => {
    props.rows()
    return props.row.members
  })
  const latest = () => members()[members().length - 1]
  const tag = createMemo(() => {
    props.rows()
    return props.row.tag
  })
  const [pinned, setPinned] = createSignal<ReactionNode | null>(null)
  const open = () => props.controls.isOpen(key)
  const shown = () => {
    const chosen = pinned()
    return chosen && members().includes(chosen) ? chosen : latest()
  }

  createEffect(on(open, (isOpen) => setPinned(isOpen ? (untrack(pinned) ?? untrack(latest)) : null)))
  createEffect(() => {
    const node = props.requested()
    if (node && untrack(members).includes(node)) {
      setPinned(node)
      props.controls.setOpen(key, true)
    }
  })

  return (
    <WorkRow
      node={shown()}
      root
      openKey={key}
      tag={tag()}
      repeats={{ occurrences: members(), choose: setPinned }}
      controls={props.controls}
    />
  )
}

/** The row to keep in place: the one under the pointer, or else the one at the top of the view */
function anchorRow(list: HTMLElement, pointer: { x: number; y: number } | null): Element | null {
  const bounds = list.getBoundingClientRect()
  const at =
    pointer && pointer.y >= bounds.top && pointer.y < bounds.bottom
      ? document.elementFromPoint(pointer.x, pointer.y)
      : document.elementFromPoint(bounds.left + bounds.width / 2, bounds.top + 40)
  return at?.closest('.reactions-list .work-row') ?? list.querySelector('.reactions-list > ol > .work-row')
}

/** What a root's row reads, leaving out times and values */
function rowLine(node: ReactionNode): string {
  const { what, subject, after } = describeWork(node)
  return [node.work.label, node.work.by, what, subject, after, effectSummary(node)].join('|')
}

/** A few letters standing for `text` (FNV-1a) */
function shortHash(text: string): string {
  let hash = 0x811c9dc5
  for (let i = 0; i < text.length; i++) hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193)
  return (hash >>> 0).toString(36).slice(0, 4)
}

/** Counts `[value, label]` pairs into filter options, in the order each value first shows up */
function countOptions(pairs: [string, string][]): FilterOption[] {
  const options = new Map<string, FilterOption>()
  for (const [value, label] of pairs) {
    const option = options.get(value)
    if (option) option.count! += 1
    else options.set(value, { value, label, count: 1 })
  }
  return [...options.values()].sort((a, b) => a.label.localeCompare(b.label))
}
