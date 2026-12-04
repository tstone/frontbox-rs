import { ToggleGroup } from '@ark-ui/solid/toggle-group'
import { ChevronRight } from 'lucide-solid'
import { createEffect, createMemo, createResource, createSignal, For, Match, Show, Switch } from 'solid-js'
import { machine } from '../../state/console'
import { metricTotals, queryMetricBars, queryMetrics } from '../../state/metricsQuery'
import type { BarRange } from '../../types/generated/BarRange'
import type { Bars } from '../../types/generated/Bars'
import type { CounterBars } from '../../types/generated/CounterBars'
import type { CounterTotal } from '../../types/generated/CounterTotal'
import type { DeadSwitchList } from '../../types/generated/DeadSwitchList'
import MetricChart from './MetricChart'
import { barDetail, barTime, barValues, FORMS, formatValue, RANGES, rangeValue, type MetricForm } from './metricForms'
import './MetricsTab.css'

const UNCATEGORIZED = 'Other'
const DEAD_SWITCHES = 'Dead Switches'
const STORAGE_KEY = 'frontbox.metrics'

type Saved = { range: BarRange; form: MetricForm; open: string[] }

function readSaved(): Saved {
  const fallback: Saved = { range: 'ThreeDays', form: 'total', open: [] }
  try {
    return { ...fallback, ...JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') }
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

export default function MetricsTab() {
  const saved = readSaved()
  const [range, setRange] = createSignal<BarRange>(saved.range)
  const [form, setForm] = createSignal<MetricForm>(saved.form)
  const [open, setOpen] = createSignal<string[]>(saved.open)
  // bumped by Refresh, so open sections read their bars again
  const [refreshed, setRefreshed] = createSignal(0)
  createEffect(() => writeSaved({ range: range(), form: form(), open: open() }))

  // the reply goes back on the socket that asked, so ask again after reconnecting
  createEffect(() => {
    if (machine.connection === 'connected') queryMetrics()
  })

  const refresh = () => {
    queryMetrics()
    setRefreshed((count) => count + 1)
  }

  const toggle = (name: string) =>
    setOpen((names) => (names.includes(name) ? names.filter((n) => n !== name) : [...names, name]))

  const groups = createMemo(() => {
    const byCategory = new Map<string, CounterTotal[]>()
    for (const counter of metricTotals()?.counters ?? []) {
      const category = counter.category ?? UNCATEGORIZED
      byCategory.set(category, [...(byCategory.get(category) ?? []), counter])
    }
    return [...byCategory.entries()]
  })

  return (
    <div class="metrics-tab pane">
      <header class="metrics-controls">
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
        <button type="button" class="refresh" onClick={refresh}>
          Refresh
        </button>
      </header>
      <p class="hint">
        Read from the metrics database, which counts reach within 30 seconds, and when a turn or game ends. Per game and %
        of games only take in what was counted during games.
      </p>
      <Switch>
        <Match when={!metricTotals()}>
          <p class="empty">Loading…</p>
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
          <For each={groups()}>
            {([category, counters]) => (
              <CategorySection
                name={category}
                counters={counters}
                open={open().includes(category)}
                onToggle={() => toggle(category)}
                range={range()}
                form={form()}
                refreshed={refreshed()}
              />
            )}
          </For>
          <Show when={metricTotals()!.dead_switches}>
            {(dead) => (
              <DeadSwitchSection
                list={dead()}
                open={open().includes(DEAD_SWITCHES)}
                onToggle={() => toggle(DEAD_SWITCHES)}
              />
            )}
          </Show>
        </Match>
      </Switch>
    </div>
  )
}

function SectionHeader(props: { name: string; count: string; open: boolean; onToggle: () => void }) {
  return (
    <button type="button" class="section-header" aria-expanded={props.open} onClick={props.onToggle}>
      <ChevronRight class="chevron" size={16} />
      <span class="name">{props.name}</span>
      <span class="count">{props.count}</span>
    </button>
  )
}

function CategorySection(props: {
  name: string
  counters: CounterTotal[]
  open: boolean
  onToggle: () => void
  range: BarRange
  form: MetricForm
  refreshed: number
}) {
  // the one counter shown with a large chart, by metric
  const [expanded, setExpanded] = createSignal<string | null>(null)
  const [bars] = createResource(
    () =>
      props.open &&
      machine.connection === 'connected' && {
        metrics: props.counters.map((counter) => counter.metric),
        range: props.range,
        refreshed: props.refreshed,
      },
    (query) => queryMetricBars(query.metrics, query.range, false),
  )

  return (
    <section class="metrics-section" classList={{ open: props.open }}>
      <SectionHeader
        name={props.name}
        count={`${props.counters.length} ${props.counters.length === 1 ? 'counter' : 'counters'}`}
        open={props.open}
        onToggle={props.onToggle}
      />
      <Show when={props.open}>
        <div class="cards">
          <For each={props.counters}>
            {(counter, index) => (
              <CounterCard
                counter={counter}
                bars={bars.latest ?? null}
                counterBars={bars.latest?.counters[index()] ?? null}
                range={props.range}
                form={props.form}
                refreshed={props.refreshed}
                expanded={expanded() === counter.metric}
                onToggle={() => setExpanded((metric) => (metric === counter.metric ? null : counter.metric))}
              />
            )}
          </For>
        </div>
      </Show>
    </section>
  )
}

function CounterCard(props: {
  counter: CounterTotal
  bars: Bars | null
  counterBars: CounterBars | null
  range: BarRange
  form: MetricForm
  refreshed: number
  expanded: boolean
  onToggle: () => void
}) {
  const value = () => (props.bars && props.counterBars ? rangeValue(props.bars, props.counterBars, props.form) : null)
  const rangeText = () => RANGES.find((item) => item.range === props.range)?.long ?? ''
  const valueText = () => {
    if (!props.bars) return '…'
    return formatValue(value(), props.form)
  }
  const caption = () => {
    if (props.bars && value() === null) return `No games in ${rangeText()}`
    switch (props.form) {
      case 'total':
        return `In ${rangeText()}`
      case 'per_game':
        return `Per game in ${rangeText()}`
      case 'share_of_games':
        return `Of games in ${rangeText()}`
    }
  }

  // the large chart's own, finer bars
  const [fine] = createResource(
    () =>
      props.expanded &&
      machine.connection === 'connected' && {
        metric: props.counter.metric,
        range: props.range,
        refreshed: props.refreshed,
      },
    (query) => queryMetricBars([query.metric], query.range, true),
  )

  return (
    <article class="counter-card" classList={{ expanded: props.expanded }}>
      <button
        type="button"
        class="card-header"
        aria-expanded={props.expanded}
        title={props.expanded ? 'Show smaller' : 'Show a larger chart'}
        onClick={props.onToggle}
      >
        <span class="label">{props.counter.label}</span>
        <span class="big mono">{valueText()}</span>
        <span class="caption">{caption()}</span>
      </button>
      <Show
        when={props.expanded}
        fallback={
          <Show when={props.bars && props.counterBars}>
            <Sparkline bars={props.bars!} counter={props.counterBars!} form={props.form} />
          </Show>
        }
      >
        <Show when={props.counter.desc || props.counter.metric !== props.counter.label}>
          <p class="desc">
            {props.counter.desc}
            <Show when={props.counter.metric !== props.counter.label}>
              <span class="key mono">{props.counter.metric}</span>
            </Show>
          </p>
        </Show>
        <Show when={fine.latest} fallback={<div class="metric-chart" />}>
          {(bars) => <MetricChart bars={bars()} counter={bars().counters[0]} form={props.form} />}
        </Show>
      </Show>
      <p class="lifetime">
        {props.counter.total.toLocaleString()} all time
        <Show when={props.counter.reset_at}>
          {(at) => (
            <>
              {' · '}
              {props.counter.since_reset.toLocaleString()} since reset on {new Date(at()).toLocaleDateString()}
            </>
          )}
        </Show>
      </p>
    </article>
  )
}

/** A small bar chart with a tooltip on each bar */
function Sparkline(props: { bars: Bars; counter: CounterBars; form: MetricForm }) {
  const values = () => barValues(props.bars, props.counter, props.form)
  const tallest = () => Math.max(1, ...values().map((value) => value ?? 0))
  const HEIGHT = 40
  const width = () => values().length
  return (
    <svg class="sparkline" viewBox={`0 0 ${width()} ${HEIGHT}`} preserveAspectRatio="none" role="img">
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
    </svg>
  )
}

function DeadSwitchSection(props: { list: DeadSwitchList; open: boolean; onToggle: () => void }) {
  const count = () => {
    if (props.list.games < props.list.needed_games) return `after ${props.list.needed_games} games`
    return `${props.list.switches.length} ${props.list.switches.length === 1 ? 'switch' : 'switches'}`
  }
  return (
    <section class="metrics-section" classList={{ open: props.open }}>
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
                <For each={props.list.switches}>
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
