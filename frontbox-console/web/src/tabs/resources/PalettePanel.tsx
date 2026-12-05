import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from 'solid-js'
import { machine, sendToMachine } from '../../state/console'
import { machinePreviewAvailable, machinePreviewRunning, setMachinePreview, showOnMachine } from '../../state/machinePreview'
import {
  deletePalette,
  dmdTwins,
  fromHex,
  ordered,
  PALETTE_ORDERS,
  paletteOrder,
  palettes,
  palettesFailed,
  paletteCredit,
  parsePalette,
  refreshPalettes,
  savePalette,
  setPaletteOrder,
  toHex,
  type Rgb,
} from '../../state/palettes'
import * as icons from '../../components/icons'
import type { DisplayView } from '../../types/generated/DisplayView'
import type { PaletteInfo } from '../../types/generated/PaletteInfo'
import type { ConfigDomainValue } from '../../types/generated/ConfigDomainValue'
import { ConfigControl } from '../config/ConfigTab'
import { HoldButton } from '../color/HoldButton'
import './PalettePanel.css'

/** `FORCE_PALETTE`'s key, in `frontbox-scene/src/forced_palette.rs` */
const FORCE_PALETTE = 'force_palette'

/** Where a new palette goes in the content folder */
const FOLDER = 'palettes/'

/**
 * The game's palette, which the scene editor's color picker offers, and the others there are to try. On the machine, the
 * DMD shows the palette's swatches and the lights the current entry.
 */
export default function PalettePanel() {
  onMount(refreshPalettes)

  const [chosen, setChosen] = createSignal<string | null>(null)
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
  const shown = createMemo(() => ordered(colors(), paletteOrder()))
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
    showOnMachine({ source: { Ron: ron }, time: 0, cycle: null, seed: 0, playing: false, music: null })
  })

  /** The palettes listed: the game's first, then those being tried, then the rest */
  const listed = () => {
    const list = all()
    return [...list.filter((palette) => palette.name === game()), ...list.filter((palette) => palette.name !== game())]
  }
  const badge = (palette: PaletteInfo) => paletteBadge(palette, game())

  return (
    <div class="palette-tab">
      <div class="palette-main">
        <select class="palette-select" aria-label="Palette" value={selectedName()} onChange={(e) => choose(e.currentTarget.value)}>
          <For each={listed()}>{(palette) => <option value={palette.name}>{paletteTitle(palette, game(), gameFromCode())}</option>}</For>
        </select>

        <header class="palette-header">
          <div class="palette-heading">
            <div class="palette-title-row">
              <h2>{selected() ? paletteTitle(selected()!, game(), gameFromCode()) : 'No palette'}</h2>
              <Show when={selected() && badge(selected()!)}>{(shown) => <span class={`palette-badge ${shown().tone}`}>{shown().label}</span>}</Show>
            </div>
            <p class="palette-meta">
              <Show when={selected()}>{(palette) => paletteMeta(palette(), game(), gameFromCode()).join(' · ')}</Show>
            </p>
          </div>
          <div class="palette-actions">
            <Show when={selectedName() === game() && hasGamePalette() && !gameFromCode()}>
              <button type="button" onClick={removeFromGame} title="Remove the game’s palette.hex, which goes back to frontbox’s default">
                <icons.Undo2 aria-hidden="true" /> Go back to the default
              </button>
            </Show>
            <Show when={trying()}>
              <button type="button" onClick={keep} title="Save it to the content folder, to keep it in the list">
                <icons.Download aria-hidden="true" /> Save to content folder
              </button>
            </Show>
            <Show when={selected() && selectedName() !== game() && !selected()?.error}>
              <button type="button" class="primary" onClick={useForGame} title="Copy it to the game’s palette.hex">
                Use for this game
              </button>
            </Show>
          </div>
        </header>

        <Show when={palettesFailed()}>
          <p class="palette-error">Couldn’t read the machine’s palettes.</p>
        </Show>
        <Show when={failure()}>{(text) => <p class="palette-error">{text()}</p>}</Show>
        <Show when={selected()?.error}>{(text) => <p class="palette-error">{text()}</p>}</Show>

        <section class="palette-card">
          <div class="palette-card-bar">
            <h3 class="pane-title">Colors</h3>
            <div class="palette-segmented" role="radiogroup" aria-label="Order">
              <For each={PALETTE_ORDERS}>
                {(o) => (
                  <button type="button" role="radio" aria-checked={paletteOrder() === o.id} classList={{ active: paletteOrder() === o.id }} title={o.label} onClick={() => setPaletteOrder(o.id)}>
                    {o.short}
                  </button>
                )}
              </For>
            </div>
          </div>

          <Show when={current()}>
            {(rgb) => (
              <div class="palette-step">
                <button type="button" class="palette-icon-button" aria-label="Previous entry" title="Previous entry" onClick={() => move(-1)}>
                  <icons.ChevronLeft aria-hidden="true" />
                </button>
                <span class="palette-step-swatch" style={{ background: toHex(rgb()) }} />
                <span class="palette-step-name">
                  <span class="mono">{toHex(rgb())}</span>
                  <span class="mono muted">rgb {rgb().join(', ')}</span>
                </span>
                <span class="palette-step-count muted">
                  {Math.min(step(), shown().length - 1) + 1} / {shown().length}
                </span>
                <button type="button" class="palette-icon-button" aria-label="Next entry" title="Next entry" onClick={() => move(1)}>
                  <icons.ChevronRight aria-hidden="true" />
                </button>
              </div>
            )}
          </Show>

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
            <div class="palette-callout">
              <p>
                <strong>
                  {twins().length === 1 ? '1 group looks' : `${twins().length} groups look`} the same on the DMD
                </strong>{' '}
                with its current correction. They’re outlined dashed above.
              </p>
              <ul class="twins">
                <For each={twins()}>
                  {(group) => (
                    <li>
                      <For each={group}>
                        {(at) => (
                          <span class="twin">
                            <span class="twin-swatch" style={{ background: toHex(colors()[at]) }} />
                            <span class="mono">{toHex(colors()[at])}</span>
                          </span>
                        )}
                      </For>
                    </li>
                  )}
                </For>
              </ul>
            </div>
          </Show>
        </section>

        <section class="palette-card">
          <h3 class="pane-title">On the machine</h3>
          <div class="palette-setting">
            <div class="palette-setting-about">
              <span class="palette-setting-label">Show this palette</span>
              <span class="palette-setting-desc">Its colors on the DMD, and the current one on the lights, while no game is running.</span>
            </div>
            <Show when={machinePreviewAvailable()} fallback={<span class="palette-setting-desc">This build has no EditorPreviewSystem.</span>}>
              <button type="button" classList={{ active: machinePreviewRunning() }} aria-pressed={machinePreviewRunning()} onClick={() => setMachinePreview(!machinePreviewRunning())}>
                <icons.Monitor aria-hidden="true" /> {machinePreviewRunning() ? 'Showing' : 'Show'}
              </button>
            </Show>
          </div>
          <Show when={machine.configs[FORCE_PALETTE]}>
            {(config) => (
              <div class="palette-setting">
                <div class="palette-setting-about">
                  <span class="palette-setting-label">Force the palette</span>
                  <span class="palette-setting-desc">
                    Shows every color as its nearest on this palette, without changing scenes. Away from this tab, it’s the game’s.
                  </span>
                </div>
                <div class="palette-setting-control">
                  <ConfigControl config={config()} />
                  <CompareButton />
                </div>
              </div>
            )}
          </Show>
        </section>
      </div>

      <aside class="palette-side">
        <section class="palette-side-group palette-library">
          <h3 class="pane-title">Palettes</h3>
          <p class="palette-side-hint">
            The game’s is what the scene editor’s color picker offers. {gameFromCode() ? 'It has no palette.hex, so it’s frontbox’s default.' : 'It’s the game’s palette.hex.'}
          </p>
          <ul class="palette-list">
            <For each={listed()}>
              {(palette) => (
                <li>
                  <button type="button" classList={{ active: palette.name === selectedName() }} aria-current={palette.name === selectedName()} onClick={() => choose(palette.name)}>
                    <span class="palette-list-title">
                      <span class="palette-list-name">{paletteTitle(palette, game(), gameFromCode())}</span>
                      <Show when={badge(palette)}>{(shown) => <span class={`palette-badge ${shown().tone}`}>{shown().label}</span>}</Show>
                      <span class="palette-list-count">{palette.colors.length}</span>
                    </span>
                    <PaletteStrip colors={palette.colors} />
                  </button>
                </li>
              )}
            </For>
          </ul>
        </section>

        <AddPalette onAdded={choose} onFailed={setFailure} onTry={tryLospec} />
      </aside>
    </div>
  )
}

/** A palette's colors in a thin strip, in the order shown */
function PaletteStrip(props: { colors: string[] }) {
  const inOrder = createMemo(() => {
    const rgb = props.colors.map(fromHex)
    return ordered(rgb, paletteOrder()).map((at) => props.colors[at])
  })
  return (
    <span class="palette-strip" aria-hidden="true">
      <For each={inOrder()}>{(hex) => <span style={{ background: `#${hex}` }} />}</For>
    </span>
  )
}

/** Shows colors as they are while held, for comparing with the palette forced */
function CompareButton() {
  const off: ConfigDomainValue = { Choice: 0 }
  const forced = () => machine.configs[FORCE_PALETTE]?.value
  const isOff = () => {
    const value = forced()
    return !value || ('Choice' in value && value.Choice === 0)
  }
  let before: ConfigDomainValue | undefined
  const set = (value: ConfigDomainValue) => sendToMachine({ type: 'SetConfig', key: FORCE_PALETTE, value })

  return (
    <HoldButton
      disabled={isOff()}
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
    <form class="palette-field" onSubmit={submit}>
      <span class="palette-field-label">
        From Lospec{' '}
        <a class="palette-field-link" href="https://lospec.com/palette-list" target="_blank" rel="noreferrer" title="Lospec's list of palettes, in a new tab">
          Browse palettes <icons.ExternalLink aria-hidden="true" />
        </a>
      </span>
      <div class="palette-field-row">
        <input
          type="text"
          placeholder="Name or link, like jehkoba32"
          value={text()}
          onInput={(e) => setText(e.currentTarget.value)}
          spellcheck={false}
          autocapitalize="off"
          aria-label="Lospec palette name or link"
          title="A palette’s name or link from lospec.com/palette-list. Nothing is saved until you ask."
        />
        <button type="submit" disabled={!slug() || busy()}>
          {busy() ? 'Fetching…' : 'Try it'}
        </button>
      </div>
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
    <section class="palette-side-group">
      <h3 class="pane-title">Add a palette</h3>
      <LospecField onTry={props.onTry} />

      <div class="palette-field">
        <span class="palette-field-label">From a .hex file or pasted colors</span>
        <input
          type="text"
          placeholder="Name, like jehkoba32"
          aria-label="Name"
          value={name()}
          onInput={(e) => setName(e.currentTarget.value)}
          spellcheck={false}
          title="Letters, digits, - and _"
        />
        <textarea class="mono" rows={4} aria-label="Colors" placeholder={'000000\n00021c\n1c284d'} value={text()} onInput={(e) => setText(e.currentTarget.value)} spellcheck={false} />
        <Show when={colors()}>
          {(found) => (
            <>
              <PaletteStrip colors={found().map((rgb) => toHex(rgb).slice(1))} />
              <span class="palette-side-hint">
                {found().length} colors
                <Show when={parsed() && paletteCredit(parsed()!)}>{(credit) => <> · {credit()}</>}</Show>
              </span>
            </>
          )}
        </Show>
        <div class="palette-field-row">
          <label class="palette-file-button" title="A .hex file, as from Lospec’s Download menu">
            Load file…
            <input type="file" accept=".hex,text/plain" onChange={(e) => load(e.currentTarget.files?.[0])} />
          </label>
          <button type="button" class="primary" disabled={!ready()} onClick={add} title={name().trim() ? fileName() : undefined}>
            {taken() ? 'Replace' : 'Add'}
          </button>
        </div>
      </div>
    </section>
  )
}

/** What a palette's called: its title, or its file's name */
function paletteTitle(palette: PaletteInfo, game: string, gameFromCode: boolean): string {
  if (palette.title) return palette.title
  if (palette.name === game) return gameFromCode ? 'Frontbox default' : 'Game palette'
  if (palette.name.startsWith(LOSPEC)) return palette.name.slice(LOSPEC.length)
  return palette.name.replace(new RegExp(`^${FOLDER}`), '').replace(/\.hex$/, '')
}

/** The line under a palette's title: how many colors, who made it, and where it's from */
function paletteMeta(palette: PaletteInfo, game: string, gameFromCode: boolean): string[] {
  const parts = [`${palette.colors.length} colors`]
  if (palette.author) parts.push(`by ${palette.author}`)
  if (palette.name === game) parts.push(gameFromCode ? 'built into frontbox, as the game has no palette.hex' : palette.name)
  else if (palette.name.startsWith(LOSPEC)) parts.push('from Lospec')
  else parts.push(palette.name)
  return parts
}

/** A tag by a palette's title, for the game's, one not saved, and one that couldn't be read */
function paletteBadge(palette: PaletteInfo, game: string): { label: string; tone: string } | null {
  if (palette.error) return { label: 'Can’t read', tone: 'danger' }
  if (palette.name === game) return { label: 'Game', tone: 'accent' }
  if (palette.name.startsWith(LOSPEC)) return { label: 'Not saved', tone: 'warn' }
  return null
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
