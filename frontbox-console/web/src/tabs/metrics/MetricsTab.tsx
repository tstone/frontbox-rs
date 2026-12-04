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
type Saved = { range: BarRange; closed: string[]; selected: string | null }

function readSaved(): Saved {
  const fallback: Saved = { range: 'NinetyDays', closed: [], selected: null }
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}')
    return {
      range: saved.range ?? fallback.range,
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

/** How far the machine's clock can be from this device's before the page says so */
const CLOCK_TOLERANCE = 5 * 60 * 1000

/** A length of time in its largest whole unit: "3 minutes", "2 hours", "4 days" */
function durationText(millis: number): string {
  const units: [number, string][] = [
    [24 * 60 * 60 * 1000, 'day'],
    [60 * 60 * 1000, 'hour'],
    [60 * 1000, 'minute'],
  ]
  for (const [size, name] of units) {
    const count = Math.floor(millis / size)
    if (count >= 1) return `${count} ${name}${count === 1 ? '' : 's'}`
  }
  return 'less than a minute'
}

function rangeText(range: BarRange): string {
  return RANGES.find((item) => item.range === range)?.long ?? ''
}

export default function MetricsTab() {
  const saved = readSaved()
  const [range, setRange] = createSignal<BarRange>(saved.range)
  const [closed, setClosed] = createSignal<string[]>(saved.closed)
  const [selected, setSelected] = createSignal<string | null>(saved.selected)
  // bumped by Refresh, so the bars are read again
  const [refreshed, setRefreshed] = createSignal(0)
  createEffect(() => writeSaved({ range: range(), closed: closed(), selected: selected() }))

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
  // the CSS variable of a category's hue, which the machine picks so the DMD charts it the same
  const colorOf = (category: string | null) => {
    const counter = metricTotals()?.counters.find((counter) => counter.category === category)
    return `--series-${counter?.hue || 1}`
  }

  // the counter shown large: the one picked, or the first until one is
  const selectedCounter = createMemo(() => {
    const counters = metricTotals()?.counters ?? []
    return counters.find((counter) => counter.metric === selected()) ?? counters[0] ?? null
  })

  // A clock that's wrong puts metrics on the wrong days. The machine's is compared with this device's, which is
  // almost always right, and with when the metrics were last written, which it can't be earlier than.
  const clockWarning = createMemo(() => {
    const totals = metricTotals()
    if (!totals?.stored) return null
    const off = totals.machine_time - Date.now()
    if (Math.abs(off) > CLOCK_TOLERANCE) {
      return `The machine's clock is ${durationText(Math.abs(off))} ${off < 0 ? 'behind' : 'ahead of'} this device's, so metrics are landing on the wrong days. Set it with the machine's operating system.`
    }
    if (totals.last_written !== null && totals.machine_time < totals.last_written - CLOCK_TOLERANCE) {
      return `The machine's clock is behind the last metrics it wrote, so it has gone back. Set it with the machine's operating system.`
    }
    return null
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
                        color={colorOf(counters[0].category)}
                        counters={counters}
                        shown={(counter) => matches(counter.label, counter.metric)}
                        filtered={!!filter().trim()}
                        open={!closed().includes(category)}
                        onToggle={() => toggle(category)}
                        selected={selectedCounter()?.metric ?? null}
                        onSelect={setSelected}
                        range={range()}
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
                <button type="button" class="refresh" title="Read the metrics again" aria-label="Refresh" onClick={refresh}>
                  <RefreshCw size={14} />
                </button>
              </header>
              <Show when={clockWarning()}>{(warning) => <p class="clock-warning">{warning()}</p>}</Show>
              <Show when={selectedCounter()} keyed>
                {(counter) => (
                  <CounterDetail
                    counter={counter}
                    color={colorOf(counter.category)}
                    range={range()}
                    refreshed={refreshed()}
                  />
                )}
              </Show>
              <p class="hint">
                Counts reach the metrics database within 30 seconds, and when a turn or game ends. Per game and % of games
                only take in what was counted during games. The machine's clock read{' '}
                {new Date(metricTotals()!.machine_time).toLocaleString()} when these were read.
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
  // whether a counter counted anything in the range. Until the bars arrive, every counter is a card.
  const counted = (index: number) => {
    const counter = bars.latest?.counters[index]
    return !counter || sum(counter.counts) > 0
  }
  const uncountedLabel = () => (anyCounted() ? 'Nothing counted' : `Nothing counted in ${rangeText(props.range)}`)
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
  selected: boolean
  onSelect: () => void
}) {
  return (
    <button
      type="button"
      class="counter-card"
      aria-pressed={props.selected}
      title={props.counter.desc || undefined}
      onClick={props.onSelect}
    >
      <span class="label">{props.counter.label}</span>
      <Show when={props.counterBars} fallback={<span class="skeleton value-skeleton" />}>
        {(counter) => <span class="value mono">{sum(counter().counts).toLocaleString()}</span>}
      </Show>
      <Show when={props.bars && props.counterBars} fallback={<span class="skeleton sparkline-skeleton" />}>
        <Sparkline bars={props.bars!} counter={props.counterBars!} />
      </Show>
    </button>
  )
}

function CounterDetail(props: {
  counter: CounterTotal
  /** The CSS variable of its category's hue */
  color: string
  range: BarRange
  refreshed: number
}) {
  const query = () =>
    machine.connection === 'connected' && {
      metric: props.counter.metric,
      range: props.range,
      refreshed: props.refreshed,
    }
  const [bars] = createResource(query, (q) => queryMetricBars([q.metric], q.range, true))
  // the same length of time before, to compare with. All has nothing before it.
  const [previous] = createResource(
    () => props.range !== 'All' && query(),
    (q) => queryMetricBars([q.metric], q.range, false, true),
  )
  const counted = () => {
    const latest = bars.latest
    return latest ? sum(latest.counters[0].counts) : null
  }
  const games = () => (bars.latest ? sum(bars.latest.games) : 0)

  return (
    <div class="counter-detail">
      <div class="figures">
        <Figure
          value={counted() === null ? null : counted()!.toLocaleString()}
          caption={`Counted in ${rangeText(props.range)}`}
        />
        <Figure value={props.counter.total.toLocaleString()} caption={allTimeCaption(props.counter)} />
        <Show when={props.range !== 'All'}>
          <Figure
            value={previous.latest && counted() !== null ? change(counted()!, sum(previous.latest.counters[0].counts)) : null}
            caption={`Against ${beforeText(props.range)}`}
          />
        </Show>
      </div>

      <div class="chart-area">
        <Show when={bars.latest} fallback={<div class="metric-chart" />}>
          {(latest) => <MetricChart bars={latest()} counter={latest().counters[0]} form="total" color={props.color} />}
        </Show>
        <Show when={bars.loading}>
          <div class="chart-loading">
            <LoaderCircle class="spinner" size={24} aria-label="Loading" />
          </div>
        </Show>
      </div>

      <Show when={bars.latest}>
        {(latest) => (
          <>
            <div class="facts">
              <Fact label={busiestLabel(latest())} value={busiest(latest())} />
              <Fact label="Last counted" value={lastCounted(latest(), props.range)} />
              <Fact label="Games played" value={games().toLocaleString()} />
            </div>

            <Show
              when={games() > 0}
              fallback={
                <p class="no-games">
                  No games were played in {rangeText(props.range)}, so there's nothing per game to show.
                </p>
              }
            >
              <div class="game-charts">
                <For each={['per_game', 'share_of_games'] as MetricForm[]}>
                  {(form) => (
                    <div class="game-chart">
                      <div class="game-chart-heading">
                        <span class="label">{form === 'per_game' ? 'Per game' : '% of games counted in'}</span>
                        <span class="value mono">{formatValue(rangeValue(latest(), latest().counters[0], form), form)}</span>
                      </div>
                      <MetricChart bars={latest()} counter={latest().counters[0]} form={form} color={props.color} compact />
                    </div>
                  )}
                </For>
              </div>
            </Show>
          </>
        )}
      </Show>
    </div>
  )
}

function Figure(props: { value: string | null; caption: string }) {
  return (
    <div class="figure">
      <Show when={props.value !== null} fallback={<span class="skeleton big-skeleton" />}>
        <span class="big mono">{props.value}</span>
      </Show>
      <p class="caption">{props.caption}</p>
    </div>
  )
}

function Fact(props: { label: string; value: string }) {
  return (
    <div class="fact">
      <span class="label">{props.label}</span>
      <span class="value">{props.value}</span>
    </div>
  )
}

function allTimeCaption(counter: CounterTotal): string {
  if (counter.reset_at === null) return 'All time'
  return `All time · ${counter.since_reset.toLocaleString()} since reset on ${new Date(counter.reset_at).toLocaleDateString()}`
}

/** "the 90 days before", for "the last 90 days" */
function beforeText(range: BarRange): string {
  return rangeText(range).replace(/^the last /, 'the ') + ' before'
}

/** How a count changed from the one before it, as "+18%", "−12%", or "New" when there was none before */
function change(now: number, before: number): string {
  if (before === 0) return now === 0 ? '—' : 'New'
  const percent = Math.round(((now - before) / before) * 100)
  return percent > 0 ? `+${percent}%` : percent < 0 ? `−${-percent}%` : 'Same'
}

const BUSIEST: Record<Bars['width'], string> = {
  Hour: 'Busiest hour',
  ThreeHours: 'Busiest 3 hours',
  Day: 'Busiest day',
  Week: 'Busiest week',
  Month: 'Busiest month',
  Year: 'Busiest year',
}

function busiestLabel(bars: Bars): string {
  return BUSIEST[bars.width]
}

/** The bar that counted the most, and what it counted */
function busiest(bars: Bars): string {
  const counts = bars.counters[0].counts
  const most = Math.max(...counts)
  if (most <= 0) return '—'
  return `${barTime(bars, counts.indexOf(most))} · ${most.toLocaleString()}`
}

/** When the counter last counted in the range, as "Today", "Yesterday", or "12 days ago" with the bar's time */
function lastCounted(bars: Bars, range: BarRange): string {
  const counts = bars.counters[0].counts
  const bar = counts.findLastIndex((count) => count > 0)
  if (bar < 0) return `Not in ${rangeText(range)}`
  const days = Math.floor((startOfToday() - startOfDay(bars.edges[bar])) / DAY)
  const ago = days <= 0 ? 'Today' : days === 1 ? 'Yesterday' : `${days} days ago`
  return `${ago} · ${barTime(bars, bar)}`
}

const DAY = 24 * 60 * 60 * 1000

function startOfDay(millis: number): number {
  const day = new Date(millis)
  day.setHours(0, 0, 0, 0)
  return day.getTime()
}

function startOfToday(): number {
  return startOfDay(Date.now())
}

/** A small bar chart with a tooltip on each bar */
function Sparkline(props: { bars: Bars; counter: CounterBars }) {
  const values = () => barValues(props.bars, props.counter, 'total')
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
                {barTime(props.bars, bar())}: {barDetail(props.bars, props.counter, 'total', bar())}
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
