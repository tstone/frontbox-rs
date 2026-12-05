import { createMemo, createSignal, For, Show } from 'solid-js'
import JsonView from '../../components/JsonView'
import SystemLink from '../../components/SystemLink'
import TraceRow, { categoryColor } from '../../components/TraceRow'
import { ChevronDown, ChevronRight } from '../../components/icons'
import { formatElapsed } from '../../lib/format'
import type { ReactionNode } from '../../lib/reactionIndex'
import type { TraceRecord } from '../../types/generated/TraceRecord'
import { systemName } from '../../state/console'
import { reactions, reactionsVersion } from '../../state/reactions'
import {
  describeWork,
  effectCount,
  effectGroups,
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

type Props = {
  node: ReactionNode
  controls: TreeControls
  /** Whether it's a root, which names who started it. Under a group, the group names who did it. */
  root?: boolean
}

/** Work the run loop handled, which opens to show what it caused, by the systems that did it */
export default function WorkRow(props: Props) {
  const work = props.node.work
  const open = () => props.controls.isOpen(work.id)
  const [showBody, setShowBody] = createSignal(false)

  const description = createMemo(() => {
    reactionsVersion()
    return describeWork(props.node)
  })
  const effects = createMemo(() => {
    reactionsVersion()
    return effectCount(props.node, description().own)
  })
  const hasBody = () => description().body !== undefined && description().body !== null
  const opens = () => effects() > 0 || work.skipped.length > 0 || work.scheduled_by !== null || reactions.causeDropped(props.node)
  const toggle = () => props.controls.setOpen(work.id, !open())

  return (
    <li class="work-row" classList={{ open: open() }} data-work={work.id}>
      <div
        class="row"
        classList={{ highlighted: props.controls.highlighted() === work.id }}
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
        <span class="dot" style={{ background: categoryColor(description().category) }} />
        <span class="time mono">{formatElapsed(work.at_ms)}</span>
        <Show when={props.root}>
          <span class="actor">{work.by !== null ? <SystemLink id={work.by} /> : rootSource(work)}</span>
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
        <Show when={description().value}>{(value) => <span class="value mono">{value()}</span>}</Show>
        <span class="fill" />
        <Show when={effects() > 0}>
          <span class="effects">
            {effects()} {effects() === 1 ? 'effect' : 'effects'}
          </span>
        </Show>
        <span class="duration mono" title="How long the run loop took to handle it">
          {formatDuration(work.duration_us)}
        </span>
        <Show when={props.root && work.game?.player != null}>
          <span class="badge">P{work.game!.player! + 1}</span>
        </Show>
      </div>
      <Show when={showBody() && hasBody()}>
        <div class="work-body">
          <JsonView data={description().body} />
        </div>
      </Show>
      <Show when={open()}>
        <WorkDetail node={props.node} own={description().own} controls={props.controls} />
      </Show>
    </li>
  )
}

/** What opening work shows: where it came from, what it skipped, and what it caused */
function WorkDetail(props: { node: ReactionNode; own: Set<TraceRecord>; controls: TreeControls }) {
  const work = props.node.work
  const groups = createMemo(() => {
    reactionsVersion()
    return effectGroups(props.node, props.own)
  })
  // the same keys keep their groups drawn
  const keys = createMemo(() => [...groups().keys()], undefined, { equals: sameItems })

  return (
    <div class="work-detail">
      <Show when={work.scheduled_by}>{(id) => <ScheduledBy id={id()} controls={props.controls} />}</Show>
      <Show when={reactions.causeDropped(props.node)}>
        <p class="note">Caused by work that's no longer held</p>
      </Show>
      <Show when={work.skipped.length > 0}>
        <details class="skipped">
          <summary>
            Skipped {work.skipped.length} inactive {work.skipped.length === 1 ? 'system' : 'systems'}
          </summary>
          <ul>
            <For each={work.skipped}>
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
        {(key) => (
          <EffectGroup
            group={key}
            effects={() => groups().get(key) ?? []}
            controls={props.controls}
          />
        )}
      </For>
    </div>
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
          {(effect) => (isWork(effect) ? <WorkRow node={effect} controls={props.controls} /> : <TraceRow record={effect} />)}
        </For>
      </ol>
    </section>
  )
}

function sameItems<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, i) => item === b[i])
}
