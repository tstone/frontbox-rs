import type { Band } from '../types/generated/Band'

/** A band other than a custom one: a preset named for what's heard in it */
export type PresetBand = Exclude<Band, { Custom: unknown }>

/** Each preset band, in the order they're offered, with its name and range in Hz, as `Band` in frontbox-gfx has them */
export const PRESET_BANDS: { band: PresetBand; label: string; about: string; from: number; to: number }[] = [
  { band: 'Kick', label: 'Kick', about: 'Kick drums, without the bass line', from: 40, to: 100 },
  { band: 'Bass', label: 'Bass', about: 'Kick drums and bass lines together', from: 40, to: 250 },
  { band: 'LowMid', label: 'Low mid', about: 'Body and warmth', from: 100, to: 400 },
  { band: 'Snare', label: 'Snare', about: 'Snares, voices, and most instruments', from: 150, to: 2000 },
  { band: 'Presence', label: 'Presence', about: 'Attack, and the edge of voices', from: 2000, to: 6000 },
  { band: 'Hats', label: 'Hats', about: 'Hi-hats, cymbals, and air', from: 6000, to: 22000 },
]

/** The middle of each octave a sound's analysis splits it into, in Hz, as `OCTAVES` in frontbox-gfx has them */
export const OCTAVES = [31.25, 62.5, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]

/** A band's range, from and to, in Hz */
export function bandRange(band: Band): [number, number] {
  if (typeof band !== 'string') return [band.Custom.from, band.Custom.to]
  const preset = PRESET_BANDS.find((each) => each.band === band)!
  return [preset.from, preset.to]
}

/**
 * Which of [`OCTAVES`] a band from `from` to `to` Hz is made of: those whose middle is in it, or the nearest one to its
 * middle for a range too narrow to hold any, as `octaves_in` in frontbox-gfx has it
 */
export function octavesIn(from: number, to: number): number[] {
  const within = OCTAVES.flatMap((middle, octave) => (middle >= from && middle <= to ? [octave] : []))
  if (within.length > 0 || !(from > 0 && to > 0)) return within
  const middle = Math.log2(Math.sqrt(from * to))
  const nearest = OCTAVES.reduce((best, each, octave) => (Math.abs(Math.log2(each) - middle) < Math.abs(Math.log2(OCTAVES[best]) - middle) ? octave : best), 0)
  return [nearest]
}

/** The loudness of a band, from a sound's octaves on the scale they share: those in it added together, scaled so its loudest is 1 */
export function bandCurve(octaves: Float32Array[], band: Band): Float32Array {
  const picked = octavesIn(...bandRange(band))
    .map((octave) => octaves[octave])
    .filter(Boolean)
  const length = picked[0]?.length ?? 0
  const curve = new Float32Array(length)
  let peak = 0
  for (let index = 0; index < length; index++) {
    let power = 0
    for (const values of picked) power += values[index] * values[index]
    curve[index] = Math.sqrt(power)
    peak = Math.max(peak, curve[index])
  }
  if (peak > 0) for (let index = 0; index < length; index++) curve[index] /= peak
  return curve
}

/** A frequency as it's read: `62.5 Hz`, `2 kHz` */
export function hertz(hz: number): string {
  return hz >= 1000 ? `${Number((hz / 1000).toFixed(1))} kHz` : `${Number(hz.toFixed(1))} Hz`
}
