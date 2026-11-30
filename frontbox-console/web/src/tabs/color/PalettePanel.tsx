import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from 'solid-js'
import { machine, sendToMachine } from '../../state/console'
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
import type { ConfigDomainValue } from '../../types/generated/ConfigDomainValue'
import { ConfigControl } from '../config/ConfigTab'
import { HoldButton } from './HoldButton'
import './PalettePanel.css'

/** `FORCE_PALETTE`'s key, in `frontbox-scene/src/forced_palette.rs` */
const FORCE_PALETTE = 'force_palette'

const ORDERS = [
  { id: 'file', label: 'File order' },
  { id: 'hue', label: 'By hue' },
  { id: 'lightness', label: 'By lightness' },
] as const
type Order = (typeof ORDERS)[number]['id']

/** Where a new palette goes in the content folder */
const FOLDER = 'palettes/'

/**
 * The game's palette, which the scene editor's color picker offers, and the others there are to try. On the machine, the
 * DMD shows the palette's swatches and the lights the current entry.
 */
export default function PalettePanel() {
  onMount(refreshPalettes)

  const [chosen, setChosen] = createSignal<string | null>(null)
  const [order, setOrder] = createSignal<Order>('file')
  const [step, setStep] = createSignal(0)
  const [failure, setFailure] = createSignal<string | null>(null)
  /** Palettes fetched from Lospec to try, which aren't saved anywhere until asked */
  const [tried, setTried] = createSignal<PaletteInfo[]>([])

  const game = () => palettes()?.game ?? ''
  const hasGamePalette = () => palettes()?.palettes.some((palette) => palette.name === game() && !palette.error) ?? false
  const all = () => [...tried(), ...(palettes()?.palettes ?? [])]
  /** The game's palette is the one frontbox comes with, as it has no palette.hex of its own */
  const gameFromCode = () => palettes()?.game_from_code ?? false
  /** The palette shown: the one chosen, or else the game's */
  const selectedName = () => chosen() ?? game()
  const selected = createMemo(() => all().find((palette) => palette.name === selectedName()))
  const trying = () => selectedName().startsWith(LOSPEC)
  const colors = createMemo(() => (selected()?.colors ?? []).map(fromHex))
  /** Indexes into `colors`, in the order they're shown */
  const shown = createMemo(() => ordered(colors(), order()))
  const current = () => {
    const at = shown()[Math.min(step(), shown().length - 1)]
    return at === undefined ? null : colors()[at]
  }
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
      if (!confirm('Remove the game’s palette.hex? It goes back to the default palette.')) return
      await deletePalette(game())
      setChosen(null)
    })

  // the machine forces the palette shown, while it isn't the game's
  const tryingOnMachine = createMemo(() =>
    machine.connection === 'connected' && selected() && selectedName() !== game() && !selected()?.error ? selected()!.colors : null,
  )
  createEffect(() => sendToMachine({ type: 'TryPalette', colors: tryingOnMachine() }))
  onCleanup(() => sendToMachine({ type: 'TryPalette', colors: null }))

  createEffect(() => {
    const lit = current()
    if (!machinePreviewRunning() || machine.connection !== 'connected' || !lit) return
    const ron = paletteScene(shown().map((at) => colors()[at]), lit, machine.displays)
    showOnMachine({ source: { Ron: ron }, time: 0, cycle: null, seed: 0, playing: false })
  })

  return (
    <div class="palette-tab">
      <div class="palette-controls">
        <div class="palette-row">
          <select
            class="palette-select"
            aria-label="Palette"
            value={selectedName()}
            onChange={(e) => choose(e.currentTarget.value)}
          >
            <For each={all()}>{(palette) => <option value={palette.name}>{paletteLabel(palette, game(), gameFromCode())}</option>}</For>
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
          <Show when={selectedName() === game() && hasGamePalette() && !gameFromCode()}>
            <button type="button" onClick={removeFromGame}>
              Go back to the default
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
              title="The palette on the DMD, and the current entry on the lights, while no game is running"
              onClick={() => setMachinePreview(!machinePreviewRunning())}
            >
              {machinePreviewRunning() ? 'On machine' : 'Show on machine'}
            </button>
          </Show>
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

      <Show when={twins().length > 0}>
        <section class="palette-section">
          <h3 class="pane-title">The same on the DMD</h3>
          <p class="hint">These show as one color on the DMD with its current correction.</p>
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
          What the scene editor’s color picker offers.{' '}
          {gameFromCode()
            ? 'The game has no palette.hex, so it’s the default, Jehkoba32.'
            : 'From the game’s palette.hex.'}
        </p>
        <Show when={machine.configs[FORCE_PALETTE]}>
          {(config) => (
            <div class="palette-row">
              <span>Force on the machine</span>
              <ConfigControl config={config()} />
              <CompareButton />
            </div>
          )}
        </Show>
        <p class="hint">
          Forcing shows every color as its nearest on the palette shown here, without changing scenes. Away from this tab,
          it’s the game’s.
        </p>
      </section>

      <AddPalette onAdded={choose} onFailed={setFailure} onTry={tryLospec} />
    </div>
  )
}

/** Shows colors as they are while held, for comparing with the palette forced */
function CompareButton() {
  const off: ConfigDomainValue = { Choice: 0 }
  const forced = () => machine.configs[FORCE_PALETTE]?.value
  let before: ConfigDomainValue | undefined
  const set = (value: ConfigDomainValue) => sendToMachine({ type: 'SetConfig', key: FORCE_PALETTE, value })

  return (
    <HoldButton
      disabled={!forced() || ('Choice' in forced()! && forced()!.Choice === 0)}
      title="Hold to see colors as they are, without the palette"
      onPress={() => {
        before = forced()
        set(off)
      }}
      onRelease={() => before && set(before)}
    >
      {(held) => (held ? 'Not forced' : 'Hold to compare')}
    </HoldButton>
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
          title="A palette’s name or link from lospec.com/palette-list. Nothing is saved until you ask."
        />
      </label>
      <button type="submit" disabled={!slug() || busy()}>
        {busy() ? 'Fetching…' : 'Try it'}
      </button>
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

/** Tries a palette from Lospec, or adds one to the content folder from a `.hex` file or pasted text */
function AddPalette(props: {
  onAdded: (name: string) => void
  onFailed: (text: string) => void
  onTry: (slug: string) => Promise<void>
}) {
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
      <LospecField onTry={props.onTry} />
      <p class="hint">
        Or paste its colors, or load its <span class="mono">.hex</span> file (Lospec’s Download menu, HEX file).
      </p>
      <label class="add-name">
        Name
        <input
          type="text"
          placeholder="jehkoba32"
          value={name()}
          onInput={(e) => setName(e.currentTarget.value)}
          spellcheck={false}
          title="Letters, digits, - and _"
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
      <Show when={colors()}>
        <p class="hint">
          {colors()!.length} colors
          <Show when={parsed() && paletteCredit(parsed()!)}>{(credit) => <>, {credit()}</>}</Show>
        </p>
      </Show>
    </section>
  )
}

function paletteLabel(palette: PaletteInfo, game: string, gameFromCode: boolean): string {
  const count = palette.colors.length
  if (palette.name === game) return gameFromCode ? `This game’s palette: ${palette.title ?? 'the default'} (${count})` : `This game’s palette (${count})`
  if (palette.name.startsWith(LOSPEC)) return `${palette.title ?? palette.name.slice(LOSPEC.length)} (${count}, from Lospec, not saved)`
  const name = palette.name.replace(/\.hex$/, '')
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

/** The scene for a palette: `colors` in the order shown as swatches on each display, and the lights on `lit` */
function paletteScene(colors: Rgb[], lit: Rgb, displays: DisplayView[]): string {
  const layers: string[] = [`Lights(lights: Every, surface: Sequence, layer: (fill: (base: ${solid(lit)})))`]
  for (const display of displays) {
    if (colors.length === 0) continue
    const name = JSON.stringify(display.name)
    const columns = columnsFor(colors.length, display)
    const rows = Math.ceil(colors.length / columns)
    const width = display.width / columns
    const height = display.height / rows
    colors.forEach((rgb, index) => {
      const x = ((index % columns) + 0.5) * width
      const y = (Math.floor(index / columns) + 0.5) * height
      layers.push(rect(name, rgb, x, y, width, height))
    })
  }
  return `Scene(version: 2, layers: [${layers.join(', ')}])`
}
