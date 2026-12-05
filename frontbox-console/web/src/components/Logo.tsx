import { For } from 'solid-js'

/** Where the sparkles go, on a 100 × 30 box, with their size. Clear of the middle, where the name is. */
const SPARKLES = [
  { x: 6, y: 7, r: 3 },
  { x: 94, y: 23, r: 3.5 },
  { x: 88, y: 5, r: 1.8 },
  { x: 12, y: 24, r: 1.6 },
]

/** Where the dots go, which are the smaller stars */
const DOTS = [
  { x: 20, y: 4 },
  { x: 52, y: 27 },
  { x: 76, y: 3 },
  { x: 97, y: 12 },
  { x: 3, y: 16 },
  { x: 33, y: 27 },
]

/** A four-pointed star: curves that pull in to the middle between each point */
const sparkle = (x: number, y: number, r: number) =>
  `M${x} ${y - r}Q${x} ${y} ${x + r} ${y}Q${x} ${y} ${x} ${y + r}Q${x} ${y} ${x - r} ${y}Q${x} ${y} ${x} ${y - r}Z`

/**
 * The name in the header, after the logo in the README: on a night sky in a wooden frame, like the backbox, with
 * "Front" in cream and "box" in orange.
 */
export default function Logo() {
  return (
    <h1 class="logo" aria-label="Frontbox">
      <svg class="logo-sky" viewBox="0 0 100 30" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
        <circle cx="50" cy="15" r="13" />
        <For each={SPARKLES}>{(s) => <path d={sparkle(s.x, s.y, s.r)} />}</For>
        <For each={DOTS}>{(d) => <circle class="logo-dot" cx={d.x} cy={d.y} r="0.6" />}</For>
      </svg>
      <span class="logo-front" aria-hidden="true">Front</span>
      <span class="logo-box" aria-hidden="true">box</span>
    </h1>
  )
}
