import { For, Show } from 'solid-js'
import JsonView from '../../components/JsonView'
import { formatElapsed, traceBody, traceType } from '../../lib/format'
import type { ReactionNode } from '../../lib/reactionIndex'
import { describeWork, formatDuration } from './describe'
import { mergedRecords } from './merge'

/** Every record an entry stands for (see `merge.ts`), each with what it carried */
export default function RecordBodies(props: { node: ReactionNode }) {
  const records = () => mergedRecords(props.node)
  return (
    <div class="record-bodies">
      <For each={records().works}>
        {(work) => (
          <section>
            <h5 class="mono">
              {work.work.label}
              {work.work.type_name ? ` ${work.work.type_name}` : ''} · #{work.work.id} · {formatElapsed(work.work.at_ms)},{' '}
              {formatDuration(work.work.duration_us)}
            </h5>
            <Show when={describeWork(work).body != null} fallback={<p class="empty">Nothing carried</p>}>
              <JsonView data={describeWork(work).body} />
            </Show>
          </section>
        )}
      </For>
      <For each={records().traces}>
        {(trace) => (
          <section>
            <h5 class="mono">{traceType(trace)} trace</h5>
            <Show when={traceBody(trace) != null} fallback={<p class="empty">Nothing carried</p>}>
              <JsonView data={traceBody(trace)} />
            </Show>
          </section>
        )}
      </For>
    </div>
  )
}
