import { ToggleGroup } from '@ark-ui/solid/toggle-group'
import { ChevronRight, Clock, LoaderCircle, RefreshCw, Search } from 'lucide-solid'
import { createEffect, createMemo, createResource, createSignal, For, Match, Show, Switch } from 'solid-js'
import { machine } from '../../state/console'
import { metricTotals, queryMetricBars, queryMetrics } from '../../state/metricsQuery'
import type { BarRange } from '../../types/generated/BarRange'
import type { Bars } from '../../types/generated/Bars'
import type { CounterBars } from '../../types/generated/CounterBars'
import type { CounterTotal } from '../../types/generated/CounterTotal'
import type { DeadSwitchList } from '../../types/generated/DeadSwitchList'
import MetricChart from './MetricChart'
import {
  barDetail,
  barTime,
  barValues,
  categoryColors,
  FORMS,
  formatValue,
  RANGES,
  rangeValue,
  sum,
  type MetricForm,
} from './metricForms'
import './MetricsTab.css'

const UNCATEGORIZED = 'Other'
const DEAD_SWITCHES = 'Dead Switches'
const STORAGE_KEY = 'frontbox.metrics-tab'

/** What the tab remembers between visits. Sections start open, so it keeps the ones that were closed. */
type Saved = { range: BarRange; form: MetricForm; closed: string[]; selected: string | null }

function readSaved(): Saved {
  const fallback: Saved = { range: 'NinetyDays', form: 'total', closed: [], selected: null }
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}')
    return {
      range: saved.range ?? fallback.range,
      form: saved.form ?? fallback.form,
      closed: Array.isArray(saved.closed) ? saved.closed : fallback.closed,
      selected: saved.selected ?? fallback.selected,
    }
  } catch {
    return fallback
  }
}

function writeSaved(saved: Saved) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(saved))
  } catch {
    // only a convenience
  }
}

function rangeText(range: BarRange): string {
  return RANGES.find((item) => item.range === range)?.long ?? ''
}

export default function MetricsTab() {
  const saved = readSaved()
  const [range, setRange] = createSignal<BarRange>(saved.range)
  const [form, setForm] = createSignal<MetricForm>(saved.form)
  const [closed, setClosed] = createSignal<string[]>(saved.closed)
  const [selected, setSelected] = createSignal<string | null>(saved.selected)
  // bumped by Refresh, so the bars are read again
  const [refreshed, setRefreshed] = createSignal(0)
  createEffect(() => writeSaved({ range: range(), form: form(), closed: closed(), selected: selected() }))

  // the reply goes back on the socket that asked, so ask again after reconnecting
  createEffect(() => {
    if (machine.connection === 'connected') queryMetrics()
  })

  const refresh = () => {
    queryMetrics()
    setRefreshed((count) => count + 1)
  }

  const toggle = (name: string) =>
    setClosed((names) => (names.includes(name) ? names.filter((n) => n !== name) : [...names, name]))

  const groups = createMemo(() => {
    const byCategory = new Map<string, CounterTotal[]>()
    for (const counter of metricTotals()?.counters ?? []) {
      const category = counter.category ?? UNCATEGORIZED
      byCategory.set(category, [...(byCategory.get(category) ?? []), counter])
    }
    return [...byCategory.entries()]
  })
  const colors = createMemo(() => categoryColors(groups().map(([category]) => category)))
  // the CSS variable of a category's hue
  const colorOf = (category: string | null) => colors().get(category ?? UNCATEGORIZED) ?? '--series-1'

  // the counter shown large: the one picked, or the first until one is
  const selectedCounter = createMemo(() => {
    const counters = metricTotals()?.counters ?? []
    return counters.find((counter) => counter.metric === selected()) ?? counters[0] ?? null
  })

  // counters whose name or key has the filter's text in it
  const [filter, setFilter] = createSignal('')
  const matches = (name: string, key = '') => {
    const text = filter().trim().toLowerCase()
    return !text || name.toLowerCase().includes(text) || key.toLowerCase().includes(text)
  }

  return (
    <div class="metrics-tab">
      <Switch>
        <Match when={!metricTotals()}>
          <p class="empty loading">
            <LoaderCircle class="spinner" size={16} /> Reading the metrics database…
          </p>
        </Match>
        <Match when={!metricTotals()!.stored}>
          <p class="empty">
            The machine keeps no metrics database. Set <code>metrics_path</code> in its boot config to keep history.
          </p>
        </Match>
        <Match when={groups().length === 0}>
          <p class="empty">Nothing counted yet.</p>
        </Match>
        <Match when={true}>
          <div class="metrics-split">
            <div class="metrics-list-pane">
              <label class="metrics-filter">
                <Search size={14} aria-hidden="true" />
                <input
                  type="search"
                  placeholder="Filter counters"
                  aria-label="Filter counters by name"
                  autocomplete="off"
                  spellcheck={false}
                  value={filter()}
                  onInput={(e) => setFilter(e.currentTarget.value)}
                  onKeyDown={(e) => e.key === 'Escape' && setFilter('')}
                />
              </label>
              <div class="metrics-list">
                <For each={groups()}>
                  {([category, counters]) => (
                    <Show when={counters.some((counter) => matches(counter.label, counter.metric))}>
                      <CategorySection
                        name={category}
                        color={colorOf(category)}
                        counters={counters}
                        shown={(counter) => matches(counter.label, counter.metric)}
                        filtered={!!filter().trim()}
                        open={!closed().includes(category)}
                        onToggle={() => toggle(category)}
                        selected={selectedCounter()?.metric ?? null}
                        onSelect={setSelected}
                        range={range()}
                        form={form()}
                        refreshed={refreshed()}
                      />
                    </Show>
                  )}
                </For>
                <Show when={metricTotals()!.dead_switches}>
                  {(dead) => (
                    <Show when={!filter().trim() || dead().switches.some((row) => matches(row.name))}>
                      <DeadSwitchSection
                        list={dead()}
                        shown={(name) => matches(name)}
                        open={!closed().includes(DEAD_SWITCHES)}
                        onToggle={() => toggle(DEAD_SWITCHES)}
                      />
                    </Show>
                  )}
                </Show>
                <Show
                  when={
                    filter().trim() &&
                    !groups().some(([, counters]) => counters.some((counter) => matches(counter.label, counter.metric))) &&
                    !metricTotals()!.dead_switches?.switches.some((row) => matches(row.name))
                  }
                >
                  <p class="empty">No counters match "{filter().trim()}".</p>
                </Show>
              </div>
            </div>
            <aside class="metrics-detail">
              <header class="metrics-controls">
                <Show when={selectedCounter()}>
                  {(counter) => (
                    <div class="detail-title">
                      <h2>{counter().label}</h2>
                      <Show when={counter().desc || counter().metric !== counter().label}>
                        <p class="desc">
                          {counter().desc}
                          <Show when={counter().metric !== counter().label}>
                            <span class="key mono">{counter().metric}</span>
                          </Show>
                        </p>
                      </Show>
                    </div>
                  )}
                </Show>
                <Clock class="range-icon" size={16} aria-hidden="true" />
                <ToggleGroup.Root
                  class="segments"
                  aria-label="Range"
                  value={[range()]}
                  onValueChange={(details) => details.value[0] && setRange(details.value[0] as BarRange)}
                >
                  <For each={RANGES}>{(item) => <ToggleGroup.Item value={item.range}>{item.label}</ToggleGroup.Item>}</For>
                </ToggleGroup.Root>
                <ToggleGroup.Root
                  class="segments"
                  aria-label="Show counts as"
                  value={[form()]}
                  onValueChange={(details) => details.value[0] && setForm(details.value[0] as MetricForm)}
                >
                  <For each={FORMS}>{(item) => <ToggleGroup.Item value={item.form}>{item.label}</ToggleGroup.Item>}</For>
                </ToggleGroup.Root>
                <button type="button" class="refresh" title="Read the metrics again" aria-label="Refresh" onClick={refresh}>
                  <RefreshCw size={14} />
                </button>
              </header>
              <Show when={selectedCounter()} keyed>
                {(counter) => (
                  <CounterDetail
                    counter={counter}
                    color={colorOf(counter.category)}
                    range={range()}
                    form={form()}
                    refreshed={refreshed()}
                  />
                )}
              </Show>
              <p class="hint">
                Counts reach the metrics database within 30 seconds, and when a turn or game ends. Per game and % of games
                only take in what was counted during games.
              </p>
            </aside>
          </div>
        </Match>
      </Switch>
    </div>
  )
}

function SectionHeader(props: { name: string; count: string; open: boolean; loading?: boolean; onToggle: () => void }) {
  return (
    <button type="button" class="section-header" aria-expanded={props.open} onClick={props.onToggle}>
      <ChevronRight class="chevron" size={16} />
      <span class="category-dot" aria-hidden="true" />
      <span class="name">{props.name}</span>
      <span class="count">{props.count}</span>
      <Show when={props.loading}>
        <LoaderCircle class="spinner" size={14} aria-label="Loading" />
      </Show>
    </button>
  )
}

function CategorySection(props: {
  /** The CSS variable of its hue */
  color: string
  name: string
  counters: CounterTotal[]
  /** Whether the filter lets a counter show */
  shown: (counter: CounterTotal) => boolean
  /** Text is in the filter, so the section shows its matches even if it was closed */
  filtered: boolean
  open: boolean
  onToggle: () => void
  selected: string | null
  onSelect: (metric: string) => void
  range: BarRange
  form: MetricForm
  refreshed: number
}) {
  const open = () => props.open || props.filtered
  // every counter's bars are read, so typing in the filter doesn't read them again
  const [bars] = createResource(
    () =>
      open() &&
      machine.connection === 'connected' && {
        metrics: props.counters.map((counter) => counter.metric),
        range: props.range,
        refreshed: props.refreshed,
      },
    (query) => queryMetricBars(query.metrics, query.range, false),
  )
  const count = () => {
    const shown = props.counters.filter(props.shown).length
    const total = props.counters.length
    const noun = total === 1 ? 'counter' : 'counters'
    return shown === total ? `${total} ${noun}` : `${shown} of ${total} ${noun}`
  }
  // whether a counter shows more than 0 (or "—", with no games) in the range and form. Until the bars arrive, every
  // counter is a card.
  const counted = (index: number) => {
    const latest = bars.latest
    const counter = latest?.counters[index]
    if (!latest || !counter) return true
    return (rangeValue(latest, counter, props.form) ?? 0) > 0
  }
  const uncountedLabel = () => {
    const latest = bars.latest
    if (props.form !== 'total' && latest && sum(latest.games) === 0) return `No games in ${rangeText(props.range)}`
    const zero = props.form === 'share_of_games' ? '0%' : '0'
    return anyCounted() ? zero : `${zero} in ${rangeText(props.range)}`
  }
  const uncounted = () => props.counters.filter((counter, index) => props.shown(counter) && !counted(index))
  const anyCounted = () => props.counters.some((counter, index) => props.shown(counter) && counted(index))

  return (
    <section
      class="metrics-section"
      classList={{ open: open() }}
      style={{ '--category-color': `var(${props.color})` }}
    >
      <SectionHeader name={props.name} count={count()} open={open()} loading={bars.loading} onToggle={props.onToggle} />
      <Show when={open()}>
        <div class="section-body" classList={{ stale: bars.loading && !!bars.latest }}>
          <Show when={anyCounted()}>
            <div class="counter-cards">
              <For each={props.counters}>
                {(counter, index) => (
                  <Show when={props.shown(counter) && counted(index())}>
                    <CounterCard
                      counter={counter}
                      bars={bars.latest ?? null}
                      counterBars={bars.latest?.counters[index()] ?? null}
                      form={props.form}
                      selected={props.selected === counter.metric}
                      onSelect={() => props.onSelect(counter.metric)}
                    />
                  </Show>
                )}
              </For>
            </div>
          </Show>
          {/* counters at 0 take a line of names, not a card each */}
          <Show when={uncounted().length > 0}>
            <div class="uncounted">
              <span class="uncounted-label">{uncountedLabel()}</span>
              <For each={uncounted()}>
                {(counter) => (
                  <button
                    type="button"
                    class="uncounted-counter"
                    aria-pressed={props.selected === counter.metric}
                    title={counter.desc || undefined}
                    onClick={() => props.onSelect(counter.metric)}
                  >
                    {counter.label}
                  </button>
                )}
              </For>
            </div>
          </Show>
        </div>
      </Show>
    </section>
  )
}

function CounterCard(props: {
  counter: CounterTotal
  bars: Bars | null
  counterBars: CounterBars | null
  form: MetricForm
  selected: boolean
  onSelect: () => void
}) {
  const value = () => (props.bars && props.counterBars ? rangeValue(props.bars, props.counterBars, props.form) : null)
  return (
    <button
      type="button"
      class="counter-card"
      // nothing counted in the range, so it steps back and what did count stands out
      classList={{ quiet: !!props.bars && !value() }}
      aria-pressed={props.selected}
      title={props.counter.desc || undefined}
      onClick={props.onSelect}
    >
      <span class="label">{props.counter.label}</span>
      <Show when={props.bars && props.counterBars} fallback={<span class="skeleton value-skeleton" />}>
        <span class="value mono">{formatValue(value(), props.form)}</span>
      </Show>
      <Show when={props.bars && props.counterBars} fallback={<span class="skeleton sparkline-skeleton" />}>
        <Sparkline bars={props.bars!} counter={props.counterBars!} form={props.form} />
      </Show>
    </button>
  )
}

function CounterDetail(props: {
  counter: CounterTotal
  /** The CSS variable of its category's hue */
  color: string
  range: BarRange
  form: MetricForm
  refreshed: number
}) {
  const [bars] = createResource(
    () =>
      machine.connection === 'connected' && {
        metric: props.counter.metric,
        range: props.range,
        refreshed: props.refreshed,
      },
    (query) => queryMetricBars([query.metric], query.range, true),
  )
  const value = () => {
    const latest = bars.latest
    return latest ? rangeValue(latest, latest.counters[0], props.form) : null
  }
  const caption = () => {
    if (bars.latest && value() === null) return `No games in ${rangeText(props.range)}`
    switch (props.form) {
      case 'total':
        return `Counted in ${rangeText(props.range)}`
      case 'per_game':
        return `Per game in ${rangeText(props.range)}`
      case 'share_of_games':
        return `Of games in ${rangeText(props.range)}`
    }
  }

  return (
    <div class="counter-detail">
      <div class="figures">
        <div>
          <Show when={bars.latest} fallback={<span class="skeleton big-skeleton" />}>
            <span class="big mono">{formatValue(value(), props.form)}</span>
          </Show>
          <p class="caption">{caption()}</p>
        </div>
        <div>
          <span class="big mono">{props.counter.total.toLocaleString()}</span>
          <p class="caption">
            All time
            <Show when={props.counter.reset_at}>
              {(at) => (
                <>
                  {' · '}
                  {props.counter.since_reset.toLocaleString()} since reset on {new Date(at()).toLocaleDateString()}
                </>
              )}
            </Show>
          </p>
        </div>
      </div>
      <div class="chart-area">
        <Show when={bars.latest} fallback={<div class="metric-chart" />}>
          {(latest) => (
            <MetricChart
              bars={latest()}
              counter={latest().counters[0]}
              form={props.form}
              color={props.color}
            />
          )}
        </Show>
        <Show when={bars.loading}>
          <div class="chart-loading">
            <LoaderCircle class="spinner" size={24} aria-label="Loading" />
          </div>
        </Show>
      </div>
    </div>
  )
}

/** A small bar chart with a tooltip on each bar */
function Sparkline(props: { bars: Bars; counter: CounterBars; form: MetricForm }) {
  const values = () => barValues(props.bars, props.counter, props.form)
  const tallest = () => Math.max(1, ...values().map((value) => value ?? 0))
  const HEIGHT = 28
  return (
    <svg class="sparkline" viewBox={`0 0 ${values().length} ${HEIGHT}`} preserveAspectRatio="none" role="img">
      <For each={values()}>
        {(value, bar) => {
          const height = () => (value ? Math.max(1, (value / tallest()) * HEIGHT) : 0)
          return (
            <g>
              <title>
                {barTime(props.bars, bar())}: {barDetail(props.bars, props.counter, props.form, bar())}
              </title>
              {/* the whole column takes the hover, not only the bar */}
              <rect class="hit" x={bar()} y={0} width={1} height={HEIGHT} />
              <rect class="bar" x={bar() + 0.12} y={HEIGHT - height()} width={0.76} height={height()} />
            </g>
          )
        }}
      </For>
      {/* the baseline, so bars that counted nothing still read as days with nothing */}
      <line class="baseline" x1={0} x2={values().length} y1={HEIGHT - 0.5} y2={HEIGHT - 0.5} vector-effect="non-scaling-stroke" />
    </svg>
  )
}

function DeadSwitchSection(props: { list: DeadSwitchList; shown: (name: string) => boolean; open: boolean; onToggle: () => void }) {
  const count = () => {
    if (props.list.games < props.list.needed_games) return `after ${props.list.needed_games} games`
    return `${props.list.switches.length} ${props.list.switches.length === 1 ? 'switch' : 'switches'}`
  }
  return (
    <section class="metrics-section" classList={{ open: props.open }} style={{ '--category-color': 'var(--warn)' }}>
      <SectionHeader name={DEAD_SWITCHES} count={count()} open={props.open} onToggle={props.onToggle} />
      <Show when={props.open}>
        <p class="hint">
          Switches not hit in the last {props.list.needed_games} games, set by Dead Switch Games in the operator menu. A
          switch marked <code>infrequently_hit()</code> is left out.
        </p>
        <Switch>
          <Match when={props.list.games < props.list.needed_games}>
            <p class="empty">
              Switches are checked once {props.list.needed_games} games have been played ({props.list.games} so far).
            </p>
          </Match>
          <Match when={props.list.switches.length === 0}>
            <p class="empty">Every switch has been hit.</p>
          </Match>
          <Match when={true}>
            <table class="dead-switches">
              <tbody>
                <For each={props.list.switches.filter((row) => props.shown(row.name))}>
                  {(row) => (
                    <tr>
                      <td>{row.name}</td>
                      <td class="mono">{row.since_hit}</td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </Match>
        </Switch>
      </Show>
    </section>
  )
}
