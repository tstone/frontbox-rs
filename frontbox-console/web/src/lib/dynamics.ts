/**
 * How an external envelope shapes the curve it follows, as `Dynamics` in frontbox-gfx does: turned up by its gain,
 * gated below its threshold by its ratio, then slewed by its attack and release. Kept the same here so the editor's
 * graphs show what the machine does.
 */
export type Dynamics = {
  /** What the curve is multiplied by first, up to its peak at most: 1 leaves it as it is */
  gain: number
  /** Seconds to rise from 0 to the peak, at the fastest */
  attack: number
  /** Seconds to fall from the peak to 0, at the fastest */
  release: number
  /** From 0 to 1 of the peak: what's at or above it comes through as it is */
  threshold: number
  /** How many times as steeply the curve falls below the threshold: 1 for not at all, `Infinity` for a gate */
  ratio: number
}

/** A gain in decibels as what the curve is multiplied by */
export function fromDecibels(decibels: number): number {
  return 10 ** (decibels / 20)
}

/** `value`, from 0 to 1, as the gate lets it through: as it is at or above the threshold, pushed down below it */
export function gated(value: number, { threshold, ratio }: Dynamics): number {
  if (value >= threshold || threshold <= 0) return value
  return threshold * (value / threshold) ** ratio
}

/** `value`, from 0 to 1, turned up by the gain, up to the peak at most, then gated */
export function level(value: number, dynamics: Dynamics): number {
  return gated(Math.min(1, value * dynamics.gain), dynamics)
}

/** `values`, `rate` of them a second, turned up and gated, then slewed from 0 before the first */
export function shaped(values: number[], rate: number, dynamics: Dynamics): number[] {
  const most = (seconds: number) => (seconds > 0 ? 1 / (rate * seconds) : Infinity)
  const [rise, fall] = [most(dynamics.attack), most(dynamics.release)]
  let at = 0
  return values.map((value) => {
    at = Math.min(Math.max(level(value, dynamics), at - fall), at + rise)
    return at
  })
}
