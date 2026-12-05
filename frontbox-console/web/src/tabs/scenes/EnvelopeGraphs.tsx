import { level, shaped, type Dynamics } from '../../lib/dynamics'

/** Points a graph's line is drawn through */
const SAMPLES = 120

/** Values a second of the made-up sound the response is shown on, as the machine's analysis has */
const RATE = 200

/**
 * An external envelope's gain, gate and slew, drawn: what comes out for each level going in (in along, out up), and a
 * made-up sound going through both, the way the envelope follows a real one. The sound is a hum under two hits and a
 * quiet note between them, so it shows the quiet being ignored and the hits' rise and fall.
 */
export default function EnvelopeGraphs(props: { dynamics: Dynamics }) {
  const y = (value: number) => 1 - value

  const transfer = () =>
    Array.from({ length: SAMPLES + 1 }, (_, index) => {
      const value = index / SAMPLES
      return `${value},${y(level(value, props.dynamics))}`
    }).join(' ')

  /** Seconds shown: enough for the second hit's release to play out */
  const seconds = () => Math.min(5, Math.max(1, 0.6 + props.dynamics.attack + props.dynamics.release * 1.5))
  const sound = () => madeUpSound(seconds())
  const line = (values: number[]) => values.map((value, index) => `${index / (values.length - 1)},${y(value)}`).join(' ')
  const followed = () => {
    const values = shaped(sound(), RATE, props.dynamics)
    return `0,1 ${line(values)} 1,1`
  }

  return (
    <div class="scene-envelope-graphs">
      <figure>
        <svg viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">
          <line class="scene-curve-guide" x1="0" y1="1" x2="1" y2="0" />
          {/* across, as the threshold is on the level once it's turned up */}
          <line class="scene-envelope-threshold" x1="0" x2="1" y1={y(props.dynamics.threshold)} y2={y(props.dynamics.threshold)} />
          <polyline class="scene-curve-line" points={transfer()} />
        </svg>
        <figcaption>Gain and gate: in → out</figcaption>
      </figure>
      <figure>
        <svg viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">
          <line class="scene-envelope-threshold" x1="0" x2="1" y1={y(props.dynamics.threshold)} y2={y(props.dynamics.threshold)} />
          <polygon class="scene-envelope-followed" points={followed()} />
          <polyline class="scene-envelope-sound" points={line(sound())} />
        </svg>
        <figcaption>A sound, and what follows it, over {Math.round(seconds() * 10) / 10}s</figcaption>
      </figure>
    </div>
  )
}

/** A hum under two hits, the second softer, and a quiet note between them: values from 0 to 1, `RATE` a second */
function madeUpSound(seconds: number): number[] {
  const hits = [
    { at: 0.08, peak: 1, fade: 0.09 },
    { at: seconds * 0.3, peak: 0.32, fade: 0.05 },
    { at: seconds * 0.5, peak: 0.7, fade: 0.09 },
  ]
  return Array.from({ length: Math.round(seconds * RATE) }, (_, index) => {
    const time = index / RATE
    // a steady hum that wavers, the same every time it's drawn
    const hum = 0.12 + 0.05 * Math.sin(time * 71) * Math.sin(time * 23 + 1)
    const hit = Math.max(...hits.map(({ at, peak, fade }) => (time < at ? 0 : peak * Math.exp(-(time - at) / fade))))
    return Math.min(1, Math.max(hum, hit))
  })
}
