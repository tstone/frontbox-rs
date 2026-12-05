/**
 * How an external envelope shapes the curve it follows, as `Dynamics` in frontbox-gfx does: gated below its threshold by
 * its ratio, then slewed by its attack and release. Kept the same here so the editor's graphs show what the machine does.
 */
export type Dynamics = {
  /** Seconds to rise from 0 to the peak, at the fastest */
  attack: number
  /** Seconds to fall from the peak to 0, at the fastest */
  release: number
  /** From 0 to 1 of the peak: what's at or above it comes through as it is */
  threshold: number
  /** How many times as steeply the curve falls below the threshold: 1 for not at all, `Infinity` for a gate */
  ratio: number
}

/** `value`, from 0 to 1, as the gate lets it through: as it is at or above the threshold, pushed down below it */
export function gated(value: number, { threshold, ratio }: Dynamics): number {
  if (value >= threshold || threshold <= 0) return value
  return threshold * (value / threshold) ** ratio
}

/** `values`, `rate` of them a second, gated and then slewed from 0 before the first */
export function shaped(values: number[], rate: number, dynamics: Dynamics): number[] {
  const most = (seconds: number) => (seconds > 0 ? 1 / (rate * seconds) : Infinity)
  const [rise, fall] = [most(dynamics.attack), most(dynamics.release)]
  let at = 0
  return values.map((value) => {
    at = Math.min(Math.max(gated(value, dynamics), at - fall), at + rise)
    return at
  })
}
