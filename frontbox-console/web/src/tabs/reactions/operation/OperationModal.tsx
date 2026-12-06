import { createMemo, createSignal, For, Match, onCleanup, onMount, Show, Switch } from 'solid-js'
import { Portal } from 'solid-js/web'
import Chip from '../../../components/Chip'
import SystemLink from '../../../components/SystemLink'
import { mergedCount } from '../merge'
import { formatElapsed } from '../../../lib/format'
import type { ReactionNode } from '../../../lib/reactionIndex'
import { reactionsVersion } from '../../../state/reactions'
import { describeWork, formatDuration, rootSource } from '../describe'
import WorkRow, { type TreeControls } from '../WorkRow'
import FlowView from './FlowView'
import { operationWork } from './operationTree'
import WaterfallView from './WaterfallView'
import './operation.css'

/** The ways an operation can be shown. One that isn't available is planned, and shown as such. */
const VIEWS = [
  { id: 'flow', label: 'Flow', available: true },
  { id: 'waterfall', label: 'Waterfall', available: true },
  { id: 'tree', label: 'Tree', available: true },
  // over many operations rather than one: which events fed which systems, and what those did
  { id: 'range', label: 'Over a time range (later)', available: false },
] as const

type ViewId = (typeof VIEWS)[number]['id']

/**
 * One operation, large: what started it, when, and for how long, with a choice of views of everything it caused.
 * Closes on Escape or a click outside.
 */
export default function OperationModal(props: { root: ReactionNode; onClose: () => void }) {
  const [view, setView] = createSignal<ViewId>('flow')
  const operation = createMemo(() => {
    reactionsVersion()
    return operationWork(props.root)
  })
  const work = () => props.root.work
  const description = () => describeWork(props.root)
  const traceCount = () => operation().work.reduce((sum, item) => sum + item.traces.length, 0)
  const systems = () => new Set(operation().work.map((item) => item.node.work.by).filter((by) => by !== null)).size

  onMount(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && props.onClose()
    window.addEventListener('keydown', onKey)
    onCleanup(() => window.removeEventListener('keydown', onKey))
  })

  return (
    <Portal>
      <div class="operation-backdrop" onClick={(e) => e.target === e.currentTarget && props.onClose()}>
        <div class="operation-modal" role="dialog" aria-label="Operation">
          <header>
            <div class="operation-title">
              <Show when={work().on_tick}>
                <span class="muted">on a tick · </span>
              </Show>
              <strong>{work().by !== null ? <SystemLink id={work().by!} /> : rootSource(work())}</strong>{' '}
              {[description().what, description().subject, description().after].filter((part) => part).join(' ')}
            </div>
            <div class="operation-facts">
              <span class="mono">{formatElapsed(work().at_ms)}</span>
              <Chip title="From when it was handled to when the last thing it caused was">
                spans {formatDuration(Math.round(operation().toUs - operation().fromUs))}
              </Chip>
              <Chip title="Everything it caused, at any depth, with records that are one thing counted once">
                {mergedCount(props.root)} actions
              </Chip>
              <Chip title="Pieces of work, and traces systems sent">
                {operation().work.length} work · {traceCount()} traces
              </Chip>
              <Chip title="Systems that did something in it">{systems()} systems</Chip>
            </div>
            <button type="button" class="operation-close" onClick={props.onClose} title="Close (Esc)">
              ×
            </button>
          </header>
          <nav class="operation-views">
            <For each={VIEWS}>
              {(option) => (
                <button
                  type="button"
                  classList={{ on: view() === option.id }}
                  disabled={!option.available}
                  title={option.available ? undefined : 'Not built yet'}
                  onClick={() => setView(option.id)}
                >
                  {option.label}
                </button>
              )}
            </For>
          </nav>
          <div class="operation-body">
            <Switch>
              <Match when={view() === 'tree'}>
                <TreeView root={props.root} />
              </Match>
              <Match when={view() === 'flow'}>
                <FlowView root={props.root} />
              </Match>
              <Match when={view() === 'waterfall'}>
                <WaterfallView root={props.root} />
              </Match>
            </Switch>
          </div>
        </div>
      </div>
    </Portal>
  )
}

/** The list's tree, open at the top */
function TreeView(props: { root: ReactionNode }) {
  const [open, setOpen] = createSignal<ReadonlySet<number>>(new Set([props.root.work.id]))
  const controls: TreeControls = {
    isOpen: (id) => open().has(id),
    setOpen: (id, isOpen) =>
      setOpen((ids) => {
        const next = new Set(ids)
        if (isOpen) next.add(id)
        else next.delete(id)
        return next
      }),
    highlighted: () => null,
    reveal: () => {},
  }
  return (
    <ol class="operation-tree reactions-list">
      <WorkRow node={props.root} controls={controls} root />
    </ol>
  )
}
