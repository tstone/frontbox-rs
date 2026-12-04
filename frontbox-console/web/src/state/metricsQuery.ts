import { createSignal } from 'solid-js'
import type { BarRange } from '../types/generated/BarRange'
import type { Bars } from '../types/generated/Bars'
import type { MetricBarsReply } from '../types/generated/MetricBarsReply'
import type { MetricTotals } from '../types/generated/MetricTotals'
import { sendToMachine } from './console'

const [totals, setTotals] = createSignal<MetricTotals | null>(null)

/** The last totals the machine replied with; `null` until the first reply */
export const metricTotals = totals

/** Asks for every counter's total and the dead switches. The reply is read from the metrics database, so it trails by
 * up to one flush. */
export function queryMetrics() {
  sendToMachine({ type: 'QueryMetrics' })
}

/** Called by the console for the machine's reply */
export function receiveMetricTotals(reply: MetricTotals) {
  setTotals(reply)
}

let nextRequest = 0
const waiting = new Map<number, (bars: Bars | null) => void>()

/** Asks for counters' counts summed into bars over `range`, or with `previous` the same length of time just before it.
 * `fine` is for a large chart: more bars, each narrower.
 * Resolves with `null` when the machine has no metrics database or couldn't read it. */
export function queryMetricBars(
  metrics: string[],
  range: BarRange,
  fine: boolean,
  previous = false,
): Promise<Bars | null> {
  const request = nextRequest++
  return new Promise((resolve) => {
    waiting.set(request, resolve)
    sendToMachine({ type: 'QueryMetricBars', request, metrics, range, fine, previous })
  })
}

/** Called by the console for the machine's reply */
export function receiveMetricBars(reply: MetricBarsReply) {
  waiting.get(reply.request)?.(reply.bars)
  waiting.delete(reply.request)
}
