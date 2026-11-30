import { createEffect, createMemo, createSignal, For, onMount, Show } from 'solid-js'
import { machine } from '../../state/console'
import { machinePreviewAvailable, machinePreviewRunning, setMachinePreview, showOnMachine } from '../../state/machinePreview'
import {
  deletePalette,
  dmdTwins,
  fromHex,
  palettes,
  palettesFailed,
  paletteCredit,
  parsePalette,
  refreshPalettes,
  savePalette,
  toHex,
  type Rgb,
} from '../../state/palettes'
import type { DisplayView } from '../../types/generated/DisplayView'
import type { PaletteInfo } from '../../types/generated/PaletteInfo'
import { ConfigControl } from '../config/ConfigTab'
import './PalettePanel.css'

/** `FORCE_PALETTE`'s key, in `frontbox-scene/src/forced_palette.rs` */
const FORCE_PALETTE = 'force_palette'

type View = { id: string; label: string; hint: string }

/** The ways to look at a palette on the machine */
const VIEWS: View[] = [
  {
    id: 'swatches',
    label: 'DMD swatches',
    hint: 'The whole palette on the DMD. Look for entries that are hard to tell apart, and ramps whose steps aren’t even.',
  },
  {
    id: 'against',
    label: 'DMD, one against the rest',
    hint: 'The current entry fills the DMD, with every other entry on it. What matters on a DMD is how colors look next to each other: step through to see every pair.',
  },
  {
    id: 'lights',
    label: 'Lights, one at a time',
    hint: 'Every light and the DMD on the current entry: how it looks through the insert plastics, and whether it matches the display. Dark entries show as dim versions of brighter ones.',
  },
  {
    id: 'strips',
    label: 'Lights, along strips',
    hint: 'Each LED strip shows the palette from end to end, one entry per LED, and the other lights the current entry.',
  },
]

const ORDERS = [
  { id: 'file', label: 'File order' },
  { id: 'hue', label: 'By hue' },
  { id: 'lightness', label: 'By lightness' },
] as const
type Order = (typeof ORDERS)[number]['id']

/** Where a new palette goes in the content folder */
const FOLDER = 'palettes/'

/**
 * The game's palette, which the scene editor's color picker offers, and the others there are to try. Any palette can be
 * shown on the machine, on the DMD and the lights, to judge it on the hardware.
 */
export default function PalettePanel() {
  onMount(refreshPalettes)

  const [chosen, setChosen] = createSignal<string | null>(null)
  const [viewId, setViewId] = createSignal(VIEWS[0].id)
  const [order, setOrder] = createSignal<Order>('file')
  const [step, setStep] = createSignal(0)
  const [failure, setFailure] = createSignal<string | null>(null)
  /** Palettes fetched from Lospec to try, which aren't saved anywhere until asked */
  const [tried, setTried] = createSignal<PaletteInfo[]>([])

  const game = () => palettes()?.game ?? ''
  const hasGamePalette = () => palettes()?.palettes.some((palette) => palette.name === game() && !palette.error) ?? false
  const all = () => [...tried(), ...(palettes()?.palettes ?? [])]
  /** The palette shown: the one chosen, or else the game's, or else the one suggested */
  const selectedName = () => chosen() ?? (hasGamePalette() ? game() : (palettes()?.suggested ?? ''))
  const selected = createMemo(() => all().find((palette) => palette.name === selectedName()))
  const trying = () => selectedName().startsWith(LOSPEC)
  const colors = createMemo(() => (selected()?.colors ?? []).map(fromHex))
  /** Indexes into `colors`, in the order they're shown */
  const shown = createMemo(() => ordered(colors(), order()))
  const current = () => {
    const at = shown()[Math.min(step(), shown().length - 1)]
    return at === undefined ? null : colors()[at]
  }
  const view = () => VIEWS.find((v) => v.id === viewId()) ?? VIEWS[0]
  const twins = createMemo(() => dmdTwins(colors()))
  const twinned = createMemo(() => new Set(twins().flat()))

  const choose = (name: string) => {
    setChosen(name)
    setStep(0)
  }
  const move = (by: number) => {
    const count = shown().length
    if (count > 0) setStep((at) => (at + by + count) % count)
  }
  const attempt = async (work: () => Promise<void>) => {
    setFailure(null)
    try {
      await work()
    } catch (error) {
      setFailure(error instanceof Error ? error.message : String(error))
    }
  }
  /** The palette shown, with who made it, for saving */
  const toSave = () => ({ colors: colors(), title: selected()?.title ?? null, author: selected()?.author ?? null })
  const useForGame = () =>
    attempt(async () => {
      await savePalette(game(), toSave())
      choose(game())
    })
  const tryLospec = (slug: string) =>
    attempt(async () => {
      const found = await fetchLospec(slug)
      const name = LOSPEC + slug
      setTried((list) => [{ name, ...found, error: null }, ...list.filter((palette) => palette.name !== name)])
      choose(name)
    })
  const keep = () =>
    attempt(async () => {
      const name = `${FOLDER}${selectedName().slice(LOSPEC.length)}.hex`
      if (palettes()?.palettes.some((palette) => palette.name === name) && !confirm(`Replace ${name}?`)) return
      await savePalette(name, toSave())
      setTried((list) => list.filter((palette) => palette.name !== selectedName()))
      choose(name)
    })
  const removeFromGame = () =>
    attempt(async () => {
      if (!confirm('Remove the game’s palette? The color picker goes back to the named colors.')) return
      await deletePalette(game())
      setChosen(null)
    })

  createEffect(() => {
    const lit = current()
    if (!machinePreviewRunning() || machine.connection !== 'connected' || !lit) return
    const ron = paletteScene(viewId(), shown().map((at) => colors()[at]), lit, machine.displays)
    showOnMachine({ source: { Ron: ron }, time: 0, cycle: null, seed: 0, playing: false })
  })

  return (
    <div class="palette-tab">
      <LospecField onTry={tryLospec} />

      <div class="palette-controls">
        <div class="palette-row">
          <select
            class="palette-select"
            aria-label="Palette"
            value={selectedName()}
            onChange={(e) => choose(e.currentTarget.value)}
          >
            <For each={all()}>{(palette) => <option value={palette.name}>{paletteLabel(palette, game())}</option>}</For>
          </select>
          <span class="muted">
            {colors().length} colors
            <Show when={selected() && paletteCredit(selected()!)}>{(credit) => <>, {credit()}</>}</Show>
          </span>
          <Show when={trying()}>
            <button type="button" onClick={keep} title="Save it to the content folder, to keep it in this list">
              Save to content folder
            </button>
          </Show>
          <Show when={selected() && selectedName() !== game() && !selected()?.error}>
            <button type="button" onClick={useForGame} title="Copy it to the game’s palette.hex">
              Use for this game
            </button>
          </Show>
          <Show when={selectedName() === game() && hasGamePalette()}>
            <button type="button" onClick={removeFromGame}>
              Remove the game’s palette
            </button>
          </Show>
        </div>

        <div class="palette-row">
          <Show
            when={machinePreviewAvailable()}
            fallback={<p class="hint">This build can’t show palettes on the machine: it has no EditorPreviewSystem.</p>}
          >
            <button
              type="button"
              classList={{ active: machinePreviewRunning() }}
              aria-pressed={machinePreviewRunning()}
              title="Show the palette on the machine. It only comes on while no game is running."
              onClick={() => setMachinePreview(!machinePreviewRunning())}
            >
              {machinePreviewRunning() ? 'On machine' : 'Show on machine'}
            </button>
          </Show>
          <select aria-label="View" value={viewId()} onChange={(e) => setViewId(e.currentTarget.value)}>
            <For each={VIEWS}>{(v) => <option value={v.id}>{v.label}</option>}</For>
          </select>
          <select aria-label="Order" value={order()} onChange={(e) => setOrder(e.currentTarget.value as Order)}>
            <For each={ORDERS}>{(o) => <option value={o.id}>{o.label}</option>}</For>
          </select>
        </div>

        <Show when={current()}>
          {(rgb) => (
            <div class="palette-step">
              <button type="button" aria-label="Previous entry" onClick={() => move(-1)}>
                ◀
              </button>
              <span class="current-swatch" style={{ background: toHex(rgb()) }} />
              <span class="current-name mono">
                {toHex(rgb())} <span class="muted">{rgb().join(', ')}</span>
              </span>
              <button type="button" aria-label="Next entry" onClick={() => move(1)}>
                ▶
              </button>
            </div>
          )}
        </Show>
      </div>

      <Show when={palettesFailed()}>
        <p class="error">Couldn’t read the machine’s palettes.</p>
      </Show>
      <Show when={failure()}>{(text) => <p class="error">{text()}</p>}</Show>
      <Show when={selected()?.error}>{(text) => <p class="error">{text()}</p>}</Show>

      <div class="palette-swatches">
        <For each={shown()}>
          {(at, index) => (
            <button
              type="button"
              class="palette-swatch"
              classList={{ current: index() === step(), twinned: twinned().has(at) }}
              style={{ background: toHex(colors()[at]) }}
              title={`${toHex(colors()[at])}${twinned().has(at) ? ': the DMD shows it the same as another entry' : ''}`}
              aria-label={`Entry ${at + 1}, ${toHex(colors()[at])}`}
              onClick={() => setStep(index())}
            />
          )}
        </For>
      </div>

      <div class="hint-box">
        <p>{view().hint}</p>
      </div>

      <Show when={twins().length > 0}>
        <section class="palette-section">
          <h3 class="pane-title">The same on the DMD</h3>
          <p class="hint">
            These come out as the same color on the DMD with its correction as it’s set now, so a scene can’t tell them apart
            there. Dithering mixes them, but only up close.
          </p>
          <ul class="twins">
            <For each={twins()}>
              {(group) => (
                <li>
                  <For each={group}>
                    {(at) => (
                      <span class="twin">
                        <span class="current-swatch" style={{ background: toHex(colors()[at]) }} />
                        <span class="mono">{toHex(colors()[at])}</span>
                      </span>
                    )}
                  </For>
                </li>
              )}
            </For>
          </ul>
        </section>
      </Show>

      <section class="palette-section">
        <h3 class="pane-title">The game’s palette</h3>
        <p class="hint">
          The scene editor’s color picker offers the game’s palette, <span class="mono">{game()}</span> in its content folder.
          A game without one gets the named colors. Scenes keep the colors themselves, so changing the palette doesn’t
          change them. Any color can still be picked off the palette, and the picker marks those that are.
        </p>
        <Show when={machine.configs[FORCE_PALETTE]}>
          {(config) => (
            <div class="palette-row">
              <span>Force on the machine</span>
              <ConfigControl config={config()} />
            </div>
          )}
        </Show>
        <p class="hint">
          Forcing it shows every color the machine sends as the nearest on the game’s palette: scenes, colors set in code,
          images, and fades, before each output’s correction. Scenes aren’t changed. While it’s on, other palettes shown on
          the machine, and the tuning patterns, are forced onto the game’s too.
        </p>
      </section>

      <AddPalette onAdded={choose} onFailed={setFailure} />
    </div>
  )
}

/**
 * Fetches a palette from Lospec by its name there, as in `lospec.com/palette-list/<name>`, to try without saving it.
 * The browser fetches it, so the machine needn't be online.
 */
function LospecField(props: { onTry: (slug: string) => Promise<void> }) {
  const [text, setText] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const slug = () => lospecSlug(text())
  const submit = async (e: Event) => {
    e.preventDefault()
    const name = slug()
    if (!name || busy()) return
    setBusy(true)
    await props.onTry(name)
    setBusy(false)
  }

  return (
    <form class="palette-row lospec" onSubmit={submit}>
      <label class="add-name">
        Try from Lospec
        <input
          type="text"
          placeholder="jehkoba32"
          value={text()}
          onInput={(e) => setText(e.currentTarget.value)}
          spellcheck={false}
          autocapitalize="off"
          aria-label="Lospec palette name or link"
        />
      </label>
      <button type="submit" disabled={!slug() || busy()}>
        {busy() ? 'Fetching…' : 'Try it'}
      </button>
      <span class="hint">A palette’s name or link from lospec.com/palette-list. Nothing is saved until you ask.</span>
    </form>
  )
}

/** Where a palette fetched from Lospec is in the list, before its name there */
const LOSPEC = 'lospec:'

/** A Lospec palette's name from what was typed: the name, or a link to its page. `null` for neither. */
function lospecSlug(typed: string): string | null {
  const text = typed.trim().toLowerCase()
  const fromLink = /palette-list\/([a-z0-9-]+)/.exec(text)?.[1]
  const name = fromLink ?? text.replace(/\s+/g, '-')
  return /^[a-z0-9-]+$/.test(name) ? name : null
}

/**
 * A palette from Lospec: its colors as `rrggbb`, its name there, and who made it. Lospec's JSON allows a fetch from any
 * page, where its `.hex` doesn't.
 */
async function fetchLospec(slug: string): Promise<Pick<PaletteInfo, 'colors' | 'title' | 'author'>> {
  let response: Response
  try {
    response = await fetch(`https://lospec.com/palette-list/${slug}.json`)
  } catch {
    throw new Error('Couldn’t reach Lospec. The device running the console needs to be online.')
  }
  if (!response.ok) throw new Error(`Lospec has no palette named “${slug}”.`)
  const body = (await response.json().catch(() => null)) as { colors?: unknown; name?: unknown; author?: unknown } | null
  const colors = Array.isArray(body?.colors) ? body.colors.filter((c): c is string => typeof c === 'string' && /^[0-9a-f]{6}$/i.test(c)) : []
  if (colors.length === 0) throw new Error(`Lospec has no palette named “${slug}”.`)
  // one line each in the file, so nothing that would start another
  const text = (value: unknown) => (typeof value === 'string' && value.trim() ? value.replace(/\s+/g, ' ').trim() : null)
  return { colors: colors.map((hex) => hex.toLowerCase()), title: text(body?.name), author: text(body?.author) }
}

/** Adds a palette to the content folder from a `.hex` file or pasted text, as Lospec offers its palettes */
function AddPalette(props: { onAdded: (name: string) => void; onFailed: (text: string) => void }) {
  const [name, setName] = createSignal('')
  const [text, setText] = createSignal('')
  const parsed = createMemo(() => parsePalette(text()))
  const colors = () => parsed()?.colors ?? null
  const fileName = () => `${FOLDER}${name().trim().replace(/\.hex$/i, '')}.hex`
  const taken = () => palettes()?.palettes.some((palette) => palette.name === fileName()) ?? false
  const ready = () => colors() !== null && /^[a-z0-9_-]+$/i.test(name().trim().replace(/\.hex$/i, ''))

  const load = async (file: File | undefined) => {
    if (!file) return
    setText(await file.text())
    if (!name()) setName(file.name.replace(/\.hex$/i, ''))
  }
  const add = async () => {
    const palette = parsed()
    if (!palette) return
    if (taken() && !confirm(`Replace ${fileName()}?`)) return
    try {
      await savePalette(fileName(), palette)
      props.onAdded(fileName())
      setName('')
      setText('')
    } catch (error) {
      props.onFailed(error instanceof Error ? error.message : String(error))
    }
  }

  return (
    <section class="palette-section add-palette">
      <h3 class="pane-title">Add a palette</h3>
      <p class="hint">
        Paste a palette’s colors, or load its <span class="mono">.hex</span> file: on Lospec, a palette’s Download menu
        has it as HEX file. Any number of colors works.
      </p>
      <label class="add-name">
        Name
        <input
          type="text"
          placeholder="jehkoba32"
          value={name()}
          onInput={(e) => setName(e.currentTarget.value)}
          spellcheck={false}
        />
      </label>
      <textarea
        class="mono"
        rows={5}
        placeholder={'000000\n00021c\n1c284d'}
        value={text()}
        onInput={(e) => setText(e.currentTarget.value)}
        spellcheck={false}
      />
      <div class="palette-row">
        <input type="file" accept=".hex,text/plain" onChange={(e) => load(e.currentTarget.files?.[0])} />
        <button type="button" disabled={!ready()} onClick={add}>
          {taken() ? 'Replace' : 'Add'} {name().trim() ? fileName() : ''}
        </button>
      </div>
      <Show when={colors()}>
        {(found) => (
          <div class="palette-swatches small">
            <For each={found()}>{(rgb) => <span class="palette-swatch" style={{ background: toHex(rgb) }} />}</For>
          </div>
        )}
      </Show>
      <p class="hint">
        {colors() ? `${colors()!.length} colors.` : 'No colors yet.'}{' '}
        <Show when={parsed() && paletteCredit(parsed()!)}>{(credit) => <>{credit()}. </>}</Show>
        The name can have letters, digits, - and _. Lines starting with <span class="mono">; name:</span> and{' '}
        <span class="mono">; author:</span> say who made it.
      </p>
    </section>
  )
}

function paletteLabel(palette: PaletteInfo, game: string): string {
  if (palette.name === game) return `This game’s palette (${palette.colors.length})`
  const count = palette.colors.length
  if (palette.name.startsWith(LOSPEC)) return `${palette.title ?? palette.name.slice(LOSPEC.length)} (${count}, from Lospec, not saved)`
  const name = palette.name.replace(/\.hex$/, '')
  if (name.startsWith('frontbox/palettes/')) return `${palette.title ?? name.slice('frontbox/palettes/'.length)} (${count}, comes with frontbox)`
  return palette.title ? `${palette.title} (${count}, ${name})` : `${name} (${count})`
}

/** Indexes into `colors` in `order` */
function ordered(colors: Rgb[], order: Order): number[] {
  const indexes = colors.map((_, index) => index)
  if (order === 'file') return indexes
  const lch = colors.map(oklch)
  if (order === 'lightness') return indexes.sort((a, b) => lch[a][0] - lch[b][0])
  // grays first, darkest to lightest, then by hue
  const gray = (at: number) => lch[at][1] < 0.03
  return indexes.sort((a, b) => {
    if (gray(a) !== gray(b)) return gray(a) ? -1 : 1
    if (gray(a)) return lch[a][0] - lch[b][0]
    return lch[a][2] - lch[b][2] || lch[a][0] - lch[b][0]
  })
}

/** Lightness, chroma, and hue in degrees, in OKLCh */
function oklch([r, g, b]: Rgb): [number, number, number] {
  const linear = (value: number) => {
    const v = value / 255
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  }
  const [lr, lg, lb] = [linear(r), linear(g), linear(b)]
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb)
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb)
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb)
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
  const hue = ((Math.atan2(B, A) * 180) / Math.PI + 360) % 360
  return [L, Math.hypot(A, B), hue]
}

const num = (value: number) => value.toFixed(3)
const fixed = ([r, g, b]: Rgb) => `Fixed(${r}, ${g}, ${b}, 255)`
const solid = (rgb: Rgb) => `Solid(${fixed(rgb)})`

/** A rectangle filled with `rgb`, centered at (`x`, `y`) on a display */
function rect(display: string, rgb: Rgb, x: number, y: number, width: number, height: number): string {
  return `Display(display: ${display}, layer: (fill: (base: ${solid(rgb)}), region: (base: Rect(width: Fixed(${num(width)}), height: Fixed(${num(height)})), transform: [Translate(Fixed(${num(x)}, ${num(y)}))])))`
}

/** Columns for `count` cells over a display, so each is close to square */
function columnsFor(count: number, display: DisplayView): number {
  return Math.min(count, Math.max(1, Math.ceil(Math.sqrt((count * display.width) / display.height))))
}

/** The lights that are LEDs along a strip, as each strip's lights in order: those of a definition with a count */
function strips(): string[][] {
  const byStrip = new Map<string, { index: number; name: string }[]>()
  for (const light of Object.values(machine.hardware?.lights.by_name ?? {})) {
    const match = /^___child::(.+)::(\d+)$/.exec(light.name)
    if (!match) continue
    byStrip.set(match[1], [...(byStrip.get(match[1]) ?? []), { index: Number(match[2]), name: light.name }])
  }
  return [...byStrip.values()].filter((leds) => leds.length > 1).map((leds) => leds.sort((a, b) => a.index - b.index).map((led) => led.name))
}

/** The scene for a view of a palette, `colors` in the order shown, with `lit` the current entry */
function paletteScene(view: string, colors: Rgb[], lit: Rgb, displays: DisplayView[]): string {
  const layers: string[] = [`Lights(lights: Every, surface: Sequence, layer: (fill: (base: ${solid(lit)})))`]
  if (view === 'strips') {
    // two stops in a place make a hard edge, so each entry has its own stretch
    const stops = colors
      .flatMap((rgb, index) => [index / colors.length, (index + 1) / colors.length].map((at) => `(at: Fixed(${num(at)}), color: ${fixed(rgb)})`))
      .join(', ')
    for (const strip of strips()) {
      const names = strip.map((name) => JSON.stringify(name)).join(', ')
      layers.push(`Lights(lights: Names([${names}]), z: 1, surface: Sequence, layer: (fill: (base: Gradient(stops: [${stops}], style: Linear))))`)
    }
  }

  for (const display of displays) {
    const name = JSON.stringify(display.name)
    if (view === 'lights') {
      layers.push(`Display(display: ${name}, layer: (fill: (base: ${solid(lit)})))`)
      continue
    }
    const against = view === 'against'
    const cells = against ? colors.filter((rgb) => toHex(rgb) !== toHex(lit)) : colors
    if (against) layers.push(`Display(display: ${name}, layer: (fill: (base: ${solid(lit)})))`)
    if (cells.length === 0) continue
    const columns = columnsFor(cells.length, display)
    const rows = Math.ceil(cells.length / columns)
    const width = display.width / columns
    const height = display.height / rows
    // against the background, each swatch is inset so the background shows all around it
    const inset = against ? Math.min(width, height) * 0.2 : 0
    cells.forEach((rgb, index) => {
      const x = ((index % columns) + 0.5) * width
      const y = (Math.floor(index / columns) + 0.5) * height
      layers.push(rect(name, rgb, x, y, width - inset * 2, height - inset * 2))
    })
  }
  return `Scene(version: 2, layers: [${layers.join(', ')}])`
}
