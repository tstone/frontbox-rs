import { createMemo, createSignal, For, Show } from 'solid-js'
import FilterList, { type FilterOption } from '../../components/FilterList'
import { playerLabel } from '../../lib/format'
import type { ReactionNode } from '../../lib/reactionIndex'
import { machine } from '../../state/console'
import { reactions, reactionsVersion } from '../../state/reactions'
import { changedNothing, describeWork, rootKind } from './describe'
import WorkRow, { type TreeControls } from './WorkRow'
import './ReactionsTab.css'

/** How long work jumped to stays marked */
const HIGHLIGHT_MS = 2000

const playerKey =(node: ReactionNode) => String(node.work.game?.player ?? 'none')

/**
 * What happened, one root at a time: something from outside the app's systems (a switch change, a console command, a
 * timer firing, a tick), and everything it caused in turn, by the systems that did it
 */
export default function ReactionsTab() {
  // filters hold what's hidden, so values that show up later are visible by default
  const [hiddenKinds, setHiddenKinds] = createSignal<string[]>([])
  const [hiddenPlayers, setHiddenPlayers] = createSignal<string[]>([])
  const [showUneventful, setShowUneventful] = createSignal(false)
  const toggle = (list: string[], value: string, visible: boolean) =>
    visible ? list.filter((v) => v !== value) : [...list, value]

  // what's open, by work id, kept here so it survives rows being drawn again
  const [expanded, setExpanded] = createSignal<ReadonlySet<number>>(new Set())
  const [highlighted, setHighlighted] = createSignal<number | null>(null)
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
        for (let parent = node.parent; parent; parent = parent.parent) next.add(parent.work.id)
        return next
      })
      setHighlighted(id)
      setTimeout(() => setHighlighted((current) => (current === id ? null : current)), HIGHLIGHT_MS)
      // once the rows it's under have opened
      requestAnimationFrame(() => document.querySelector(`[data-work="${id}"]`)?.scrollIntoView({ block: 'center', behavior: 'smooth' }))
    },
  }

  /** Every root, oldest first, with what it's filtered by */
  const roots = createMemo(() => {
    reactionsVersion()
    return reactions.roots.map((node) => {
      const description = describeWork(node)
      return { node, kind: rootKind(node), uneventful: changedNothing(node, description.own) }
    })
  })

  // counted from the roots the toggle shows, so the counts match the list
  const shown = createMemo(() => (showUneventful() ? roots() : roots().filter((root) => !root.uneventful)))
  const kindOptions = createMemo(() => countOptions(shown().map((root) => [root.kind, root.kind])))
  const playerOptions = createMemo(() =>
    countOptions(shown().map((root) => [playerKey(root.node), playerLabel(root.node.work.game?.player ?? null)])),
  )

  // newest first, as in Events
  const visible = createMemo(() => {
    const kinds = hiddenKinds()
    const players = hiddenPlayers()
    const all = shown()
    const out: ReactionNode[] = []
    for (let i = all.length - 1; i >= 0; i--) {
      const root = all[i]
      if (kinds.includes(root.kind)) continue
      if (players.includes(playerKey(root.node))) continue
      out.push(root.node)
    }
    return out
  })

  return (
    <div class="reactions-tab">
      <div class="reactions-list pane">
        <Show
          when={visible().length > 0}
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
            <For each={visible()}>{(node) => <WorkRow node={node} controls={controls} root />}</For>
          </ol>
        </Show>
      </div>

      <aside class="reactions-sidebar pane">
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
