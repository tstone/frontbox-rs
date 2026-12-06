import { createMemo, createSignal, For, Show } from 'solid-js'
import Chip from '../../components/Chip'
import SystemLink from '../../components/SystemLink'
import TraceRow from '../../components/TraceRow'
import { ChevronDown, ChevronRight } from '../../components/icons'
import { formatElapsed } from '../../lib/format'
import type { ReactionNode } from '../../lib/reactionIndex'
import type { TraceRecord } from '../../types/generated/TraceRecord'
import { systemName } from '../../state/console'
import { reactions, reactionsVersion } from '../../state/reactions'
import RecordBodies from './RecordBodies'
import { isUnchangedState } from './merge'
import { CategoryIcon, traceCategoryOf, workCategory } from './categories'
import {
  describeWork,
  effectCount,
  effectGroups,
  effectSummary,
  formatDuration,
  isWork,
  rootSource,
  type Effect,
  type EffectGroupKey,
} from './describe'

/** What's open in the tree, kept by the tab so it survives rows being drawn again */
export type TreeControls = {
  isOpen: (id: number) => boolean
  setOpen: (id: number, open: boolean) => void
  /** The work last jumped to, which is marked */
  highlighted: () => number | null
  /** Opens everything above the work `id` and scrolls to it */
  reveal: (id: number) => void
}

/** Roots that repeat one another, shown as one row */
export type Repeats = {
  /** Oldest first */
  occurrences: ReactionNode[]
  /** Shows one occurrence's tree */
  choose: (node: ReactionNode) => void
}

type Props = {
  node: ReactionNode
  controls: TreeControls
  /** Whether it's a root, which names who started it. Under a group, the group names who did it. */
  root?: boolean
  /** What its open state is kept by, when not its work id: a row of repeats keeps one while the work it shows changes */
  openKey?: number
  repeats?: Repeats
  /**
   * Tells it apart from a row beside it whose summary reads the same but which caused something different, deeper
   * down. A few letters worked out from what it caused.
   */
  tag?: string | null
}

/**
 * Work the run loop handled, which opens to show what it caused, by the systems that did it. `node` can change, as for
 * a row of repeats showing the latest, and the row stays as it is, with only what changed drawn again.
 */
export default function WorkRow(props: Props) {
  const work = () => props.node.work
  const openKey = () => props.openKey ?? work().id
  const open = () => props.controls.isOpen(openKey())
  const [showBody, setShowBody] = createSignal(false)

  // the cached description is the same object until something under the work changes, so nothing is drawn again
  const description = createMemo(() => {
    reactionsVersion()
    return describeWork(props.node)
  })
  const effects = createMemo(() => {
    reactionsVersion()
    return effectCount(props.node)
  })
  const count = () => props.repeats?.occurrences.length ?? 1
  // what a root caused, in short, so rows can be told apart without opening them
  const summary = createMemo(() => {
    if (!props.root) return ''
    reactionsVersion()
    return effectSummary(props.node)
  })
  const hasBody = () => description().body !== undefined && description().body !== null
  const opens = () =>
    effects() > 0 ||
    count() > 1 ||
    work().skipped.length > 0 ||
    work().scheduled_by !== null ||
    reactions.causeDropped(props.node)
  const toggle = () => props.controls.setOpen(openKey(), !open())

  return (
    <li class="work-row" classList={{ open: open(), unchanged: isUnchangedState(props.node) }} data-work={work().id} data-key={openKey()}>
      <div
        class="row"
        classList={{ highlighted: props.controls.highlighted() === work().id }}
        onClick={(e) => {
          if (!(e.target as Element).closest('a, button')) toggle()
        }}
      >
        <button
          type="button"
          class="toggle"
          aria-expanded={open()}
          aria-label={open() ? 'Close' : 'Open'}
          disabled={!opens()}
          onClick={toggle}
        >
          <Show when={opens()}>{open() ? <ChevronDown size={14} /> : <ChevronRight size={14} />}</Show>
        </button>
        <span class="time mono">{formatElapsed(work().at_ms)}</span>
        <CategoryIcon category={workCategory(work())} />
        <Show when={count() > 1}>
          <Chip title={`Happened ${count()} times in a row`}>×{count()}</Chip>
        </Show>
        <Show when={props.root}>
          <Show when={work().on_tick}>
            <span class="on-tick" title="Done by a system on a tick, which caused nothing else that's listed here">
              on a tick ·
            </span>
          </Show>
          <span class="actor">{work().by !== null ? <SystemLink id={work().by!} /> : rootSource(work())}</span>
        </Show>
        <span class="what">{description().what}</span>
        <Show when={description().subject}>
          {(subject) => (
            <Show when={hasBody()} fallback={<span class="subject">{subject()}</span>}>
              <button
                type="button"
                class="subject"
                classList={{ shown: showBody() }}
                title={showBody() ? 'Hide what it carried' : 'Show what it carried'}
                onClick={() => setShowBody((shown) => !shown)}
              >
                {subject()}
              </button>
            </Show>
          )}
        </Show>
        <Show when={description().after}>{(after) => <span class="what">{after()}</span>}</Show>
        <Show when={description().value}>{(value) => <span class="value mono">{value()}</span>}</Show>
        <Show when={summary()}>
          <span class="summary" title={summary()}>
            → {summary()}
          </span>
        </Show>
        <Show when={props.tag}>
          {(tag) => (
            <span class="tag mono" title="The row beside it reads the same, but this caused something different further down">
              #{tag()}
            </span>
          )}
        </Show>
        <span class="fill" />
        <Show when={effects() > 0}>
          <Chip title={`What it caused directly: ${effects()} ${effects() === 1 ? 'action' : 'actions'}`}>{effects()}</Chip>
        </Show>
        <span class="duration mono" title="How long the run loop took to handle it">
          {formatDuration(work().duration_us)}
        </span>
        <Show when={props.root && work().game?.player != null}>
          <span class="badge">P{work().game!.player! + 1}</span>
        </Show>
      </div>
      <Show when={showBody() && hasBody()}>
        <div class="work-body">
          <RecordBodies node={props.node} />
        </div>
      </Show>
      <Show when={open()}>
        <div class="work-detail">
          <Show when={props.repeats && count() > 1}>
            <Occurrences repeats={props.repeats!} shown={props.node} />
          </Show>
          <WorkDetail node={props.node} own={description().own} controls={props.controls} />
        </div>
      </Show>
    </li>
  )
}

/** Occurrences listed at most, latest first */
const OCCURRENCES_LISTED = 40

/** When each repeat happened, each of which shows its own tree when chosen */
function Occurrences(props: { repeats: Repeats; shown: ReactionNode }) {
  const listed = () => props.repeats.occurrences.slice(-OCCURRENCES_LISTED).reverse()
  return (
    <div class="occurrences">
      <span class="note">
        {props.repeats.occurrences.length} times
        {props.repeats.occurrences.length > OCCURRENCES_LISTED && `, the latest ${OCCURRENCES_LISTED} here`}:
      </span>
      <For each={listed()}>
        {(node) => (
          <button
            type="button"
            class="occurrence mono"
            classList={{ shown: node === props.shown }}
            title={`Show what this one caused (${formatDuration(node.work.duration_us)})`}
            onClick={() => props.repeats.choose(node)}
          >
            {formatElapsed(node.work.at_ms)}
          </button>
        )}
      </For>
    </div>
  )
}

/** What opening work shows: where it came from, what it skipped, and what it caused */
function WorkDetail(props: { node: ReactionNode; own: Set<TraceRecord>; controls: TreeControls }) {
  const work = () => props.node.work
  const groups = createMemo(() => {
    reactionsVersion()
    return effectGroups(props.node)
  })
  // the same keys keep their groups drawn
  const keys = createMemo(() => [...groups().keys()], undefined, { equals: sameItems })

  return (
    <>
      <Show when={work().scheduled_by}>{(id) => <ScheduledBy id={id()} controls={props.controls} />}</Show>
      <Show when={reactions.causeDropped(props.node)}>
        <p class="note">Caused by work that's no longer held</p>
      </Show>
      <Show when={work().skipped.length > 0}>
        <details class="skipped">
          <summary>
            Skipped {work().skipped.length} inactive {work().skipped.length === 1 ? 'system' : 'systems'}
          </summary>
          <ul>
            <For each={work().skipped}>
              {(id) => (
                <li>
                  <SystemLink id={id} />
                </li>
              )}
            </For>
          </ul>
        </details>
      </Show>
      <For each={keys()}>
        {(key) => <EffectGroup group={key} effects={() => groups().get(key) ?? []} controls={props.controls} />}
      </For>
    </>
  )
}

/** For a timer firing, a link to the work that started the timer */
function ScheduledBy(props: { id: number; controls: TreeControls }) {
  const scheduler = createMemo(() => {
    reactionsVersion()
    return reactions.get(props.id)
  })
  return (
    <p class="note">
      <Show when={scheduler()} fallback={<>The timer was started by work that's no longer held</>}>
        {(node) => (
          <>
            The timer was started{' '}
            <button type="button" class="jump" onClick={() => props.controls.reveal(props.id)}>
              at {formatElapsed(node().work.at_ms)}
              {node().work.by !== null && ` by ${systemName(node().work.by!)}`}
            </button>
          </>
        )}
      </Show>
    </p>
  )
}

/** What one system, or the run loop, did in response */
function EffectGroup(props: { group: EffectGroupKey; effects: () => Effect[]; controls: TreeControls }) {
  const effects = createMemo(() => props.effects(), undefined, { equals: sameItems })
  return (
    <section class="effect-group">
      <h4>{props.group === 'run loop' ? 'Run loop' : <SystemLink id={props.group} />}</h4>
      <ol>
        <For each={effects()}>
          {(effect) => (isWork(effect) ? <WorkRow node={effect} controls={props.controls} /> : <TraceRow record={effect} icon={<CategoryIcon category={traceCategoryOf(effect)} />} />)}
        </For>
      </ol>
    </section>
  )
}

export function sameItems<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, i) => item === b[i])
}
