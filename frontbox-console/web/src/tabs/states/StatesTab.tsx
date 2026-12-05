import { createEffect, createMemo, createSignal, For, on, Show } from 'solid-js'
import FilterList from '../../components/FilterList'
import JsonView from '../../components/JsonView'
import { shortName } from '../../lib/format'
import { machine } from '../../state/console'
import './StatesTab.css'

type Source = 'frontbox' | 'game'

const SOURCE_LABELS: Record<Source, string> = { frontbox: 'Frontbox', game: 'Game' }

/** Whether a state is part of Frontbox, from one of its crates, or the game's own */
const sourceOf = (name: string): Source => (name.startsWith('frontbox_') ? 'frontbox' : 'game')

/** The states, each with one value for the whole machine, as they are now */
export default function StatesTab() {
  const [search, setSearch] = createSignal('')
  // holds what's hidden, so states set later are shown
  const [hiddenSources, setHiddenSources] = createSignal<Source[]>([])

  const names = createMemo(() => Object.keys(machine.states).sort((a, b) => shortName(a).localeCompare(shortName(b))))

  const sourceOptions = createMemo(() =>
    (['frontbox', 'game'] as const).map((source) => ({
      value: source,
      label: SOURCE_LABELS[source],
      count: names().filter((name) => sourceOf(name) === source).length,
    })),
  )

  const visible = createMemo(() => {
    const text = search().trim().toLowerCase()
    return names().filter((name) => (text === '' || name.toLowerCase().includes(text)) && !hiddenSources().includes(sourceOf(name)))
  })

  return (
    <div class="states-tab">
      <div class="states-list pane">
        <Show
          when={visible().length > 0}
          fallback={<p class="empty">{names().length > 0 ? 'Everything is filtered out.' : 'No states set yet.'}</p>}
        >
          <ol>
            <For each={visible()}>{(name) => <StateRow name={name} />}</For>
          </ol>
        </Show>
      </div>

      <aside class="states-sidebar pane">
        <input
          class="filter-input"
          type="search"
          placeholder="Filter by name"
          value={search()}
          onInput={(e) => setSearch(e.currentTarget.value)}
          onKeyDown={(e) => e.key === 'Escape' && ((e.currentTarget.value = ''), setSearch(''))}
        />
        <p class="hint">Rows flash when their value changes.</p>
        <FilterList
          title="Source"
          options={sourceOptions()}
          isChecked={(source) => !hiddenSources().includes(source as Source)}
          onChange={(source, checked) =>
            setHiddenSources((hidden) => (checked ? hidden.filter((s) => s !== source) : [...hidden, source as Source]))
          }
        />
      </aside>
    </div>
  )
}

/** A state's name and value, which flashes when the value changes */
function StateRow(props: { name: string }) {
  const value = () => machine.states[props.name]
  // a value that's an object or a list goes under the name, and a plain one beside it
  const nested = () => typeof value() === 'object' && value() !== null

  let row: HTMLLIElement | undefined
  createEffect(
    on(
      () => JSON.stringify(value()),
      () => row?.animate([{ backgroundColor: 'var(--surface-selected)' }, { backgroundColor: 'transparent' }], { duration: 1200, easing: 'ease-out' }),
      { defer: true },
    ),
  )

  return (
    <li ref={row} class="state-row" classList={{ nested: nested() }}>
      <div class="title">
        <span class="label" title={props.name}>
          {shortName(props.name)}
        </span>
        <span class="path mono">{props.name}</span>
        <span class="source" data-source={sourceOf(props.name)}>
          {SOURCE_LABELS[sourceOf(props.name)]}
        </span>
      </div>
      <div class="value">
        <JsonView data={value()} />
      </div>
    </li>
  )
}
