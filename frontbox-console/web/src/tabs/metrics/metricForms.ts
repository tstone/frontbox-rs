import type { BarRange } from '../../types/generated/BarRange'
import type { Bars } from '../../types/generated/Bars'
import type { CounterBars } from '../../types/generated/CounterBars'

/** How a counter's counts are shown: as counted, averaged over games, or as the share of games it counted in */
export type MetricForm = 'total' | 'per_game' | 'share_of_games'

export const FORMS: { form: MetricForm; label: string }[] = [
  { form: 'total', label: 'Total' },
  { form: 'per_game', label: 'Per game' },
  { form: 'share_of_games', label: '% of games' },
]

export const RANGES: { range: BarRange; label: string; long: string }[] = [
  { range: 'Day', label: '24h', long: 'the last 24 hours' },
  { range: 'ThreeDays', label: '3d', long: 'the last 3 days' },
  { range: 'TwoWeeks', label: '2w', long: 'the last 2 weeks' },
  { range: 'ThirtyDays', label: '30d', long: 'the last 30 days' },
  { range: 'NinetyDays', label: '90d', long: 'the last 90 days' },
  { range: 'Year', label: '1y', long: 'the last year' },
  { range: 'All', label: 'All', long: 'all time' },
]

/** Each bar's value in `form`. `null` for a bar with no games, when the form is relative to games. */
export function barValues(bars: Bars, counter: CounterBars, form: MetricForm): (number | null)[] {
  return counter.counts.map((count, bar) => {
    const games = bars.games[bar]
    switch (form) {
      case 'total':
        return count
      case 'per_game':
        return games ? counter.counts_in_games[bar] / games : null
      case 'share_of_games':
        return games ? (counter.games_counted_in[bar] / games) * 100 : null
    }
  })
}

/** The value over the whole range in `form`. `null` when the form is relative to games and none were played. */
export function rangeValue(bars: Bars, counter: CounterBars, form: MetricForm): number | null {
  const games = sum(bars.games)
  switch (form) {
    case 'total':
      return sum(counter.counts)
    case 'per_game':
      return games ? sum(counter.counts_in_games) / games : null
    case 'share_of_games':
      return games ? (sum(counter.games_counted_in) / games) * 100 : null
  }
}

/** A value for display: a count with separators, an average to a tenth under 10, or a whole percent */
export function formatValue(value: number | null, form: MetricForm): string {
  if (value === null) return '—'
  switch (form) {
    case 'total':
      return value.toLocaleString()
    case 'per_game':
      return value < 10 ? value.toFixed(1) : Math.round(value).toLocaleString()
    case 'share_of_games':
      return value > 0 && value < 1 ? '<1%' : `${Math.round(value)}%`
  }
}

export function sum(values: number[]): number {
  return values.reduce((total, value) => total + value, 0)
}

const time = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' })
const day = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' })
const weekday = new Intl.DateTimeFormat(undefined, { weekday: 'short', month: 'short', day: 'numeric' })
const month = new Intl.DateTimeFormat(undefined, { month: 'short', year: 'numeric' })
const longMonth = new Intl.DateTimeFormat(undefined, { month: 'long', year: 'numeric' })

/** A short label for a bar on an axis */
export function axisLabel(bars: Bars, bar: number): string {
  const start = new Date(bars.edges[bar])
  switch (bars.width) {
    case 'Hour':
    case 'ThreeHours':
      return start.getHours() === 0 ? day.format(start) : time.format(start)
    case 'Day':
    case 'Week':
      return day.format(start)
    case 'Month':
      return month.format(start)
    case 'Year':
      return String(start.getFullYear())
  }
}

/** When a bar covers, for a tooltip */
export function barTime(bars: Bars, bar: number): string {
  const start = new Date(bars.edges[bar])
  const end = new Date(bars.edges[bar + 1])
  switch (bars.width) {
    case 'Hour':
      return `${weekday.format(start)}, ${time.format(start)}`
    case 'ThreeHours':
      return `${weekday.format(start)}, ${time.format(start)}–${time.format(end)}`
    case 'Day':
      return weekday.format(start)
    case 'Week':
      return `Week of ${day.format(start)}`
    case 'Month':
      return longMonth.format(start)
    case 'Year':
      return String(start.getFullYear())
  }
}

/** A bar's value and its games, for a tooltip */
export function barDetail(bars: Bars, counter: CounterBars, form: MetricForm, bar: number): string {
  const games = bars.games[bar]
  const gamesText = `${games.toLocaleString()} ${games === 1 ? 'game' : 'games'}`
  switch (form) {
    case 'total':
      return `${counter.counts[bar].toLocaleString()} counted · ${gamesText}`
    case 'per_game':
      return games ? `${formatValue(counter.counts_in_games[bar] / games, form)} per game · ${gamesText}` : 'No games'
    case 'share_of_games':
      return games
        ? `In ${counter.games_counted_in[bar].toLocaleString()} of ${gamesText} (${formatValue((counter.games_counted_in[bar] / games) * 100, form)})`
        : 'No games'
  }
}

/** Frontbox's own categories, each with the data hue (`--series-N`) it's always shown in */
const CATEGORY_SERIES: Record<string, number> = {
  Switches: 1, // blue, as switches are elsewhere in the console
  Drivers: 2, // orange, as drivers are elsewhere in the console
  'Ball Management': 3,
  Machine: 4,
  Games: 6,
}

/** The hues a game's own categories take, unused ones first. Red is left out, as it reads as something wrong. */
const OTHER_SERIES = [5, 7, 3, 6, 4, 1, 2]

/** The CSS variable of the hue each category's charts are drawn in. Frontbox's own keep theirs, and a game's own take
 * the others in order of their names, so a category keeps its hue whatever is shown or filtered. */
export function categoryColors(categories: string[]): Map<string, string> {
  const others = categories.filter((category) => !CATEGORY_SERIES[category]).sort()
  return new Map(
    categories.map((category) => {
      const series = CATEGORY_SERIES[category] ?? OTHER_SERIES[others.indexOf(category) % OTHER_SERIES.length]
      return [category, `--series-${series}`]
    }),
  )
}
