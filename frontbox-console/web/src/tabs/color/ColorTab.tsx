import { createEffect, createMemo, createSignal, For, onCleanup, Show } from 'solid-js'
import { setConfigInt, stepConfig } from '../../state/configControl'
import { machine, sendToMachine } from '../../state/console'
import { machinePreviewAvailable, machinePreviewRunning, setMachinePreview, showOnMachine } from '../../state/machinePreview'
import type { ConfigView } from '../../types/generated/ConfigView'
import type { DisplayView } from '../../types/generated/DisplayView'
import { NAMED_COLORS } from '../../types/generated/namedColors'
import { ConfigControl } from '../config/ConfigTab'
import '../config/ConfigTab.css'
import './ColorTab.css'
import PalettePanel from './PalettePanel'

/** `COLOR_CORRECTION` in `frontbox-core/src/hardware/color_correction.rs` */
const CORRECTION_TOGGLE = 'color_correction'
/**
 * `DMD_DITHERING` in `frontbox-dmd/src/pin2dmd.rs`, listed with the DMD's correction. `DMD_FORMAT` is left to the
 * Config tab: its raw format is for trying firmware, not for tuning.
 */
const DMD_SETTINGS = ['dmd_dithering']
/** The order a correction's configs are listed in, by label */
const CORRECTION_ORDER = ['Gamma', 'Linear Segment', 'Minimum', 'Red Gain', 'Green Gain', 'Blue Gain', 'Level']
/** `LIGHTS_CORRECTION`, which every LED given no correction takes */
const DEFAULT_LIGHTS = 'Lights'
/** Every light, rather than one correction's */
const ALL = ''

/** The LEDs that take each correction, by the correction's name */
function lightsByCorrection(): Map<string, string[]> {
  const lookup = machine.hardware?.lights
  const byCorrection = new Map<string, string[]>()
  for (const light of Object.values(lookup?.by_name ?? {})) {
    if (light.address.kind !== 'Exp') continue
    const correction = lookup?.configs[light.name]?.correction ?? DEFAULT_LIGHTS
    byCorrection.set(correction, [...(byCorrection.get(correction) ?? []), light.name])
  }
  return byCorrection
}

type Rgb = [number, number, number]
type Swatch = { name: string; rgb: Rgb }

type Pattern = {
  id: string
  label: string
  swatches: Swatch[]
  /** How many swatches across the display */
  columns: number
  /** What to look for */
  hint: string[]
}

const gray = (value: number): Swatch => ({ name: String(value), rgb: [value, value, value] })
const fromHex = (hex: string): Rgb => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)) as Rgb

/** In the order to tune with, since each depends on the one before */
const PATTERNS: Pattern[] = [
  {
    id: 'gray',
    label: 'Gray steps',
    swatches: Array.from({ length: 16 }, (_, i) => gray(Math.round((i * 255) / 15))),
    columns: 16,
    hint: [
      'The steps should look evenly spaced from black to white, as they do here.',
      'If the bright steps bunch together and the middle looks washed out, raise Gamma. If the dark steps run together, raise Linear Segment. If lights stay dark on the first steps, raise Minimum.',
    ],
  },
  {
    id: 'dark',
    label: 'Dark steps',
    swatches: Array.from({ length: 16 }, (_, i) => gray(i * 4)),
    columns: 16,
    hint: [
      'The darkest shades, close together. Each step should be a little brighter than the one before.',
      'A DMD can only tell a few of these apart. If smooth dark gradients matter more to you than a fine texture up close, turn on DMD Dithering.',
    ],
  },
  {
    id: 'white',
    label: 'White and grays',
    swatches: [gray(255), gray(188), gray(128), gray(64)],
    columns: 4,
    hint: [
      'White should have no tint, and look the same on the DMD and the lights. Lower the gain of the color it leans toward.',
      'Then set each output’s Level for how bright you want it, and check white again: colors match at one brightness, not all of them.',
    ],
  },
  {
    id: 'primaries',
    label: 'Primaries and mixes',
    swatches: [
      { name: 'red', rgb: [255, 0, 0] },
      { name: 'orange', rgb: [255, 128, 0] },
      { name: 'yellow', rgb: [255, 255, 0] },
      { name: 'green', rgb: [0, 255, 0] },
      { name: 'cyan', rgb: [0, 255, 255] },
      { name: 'blue', rgb: [0, 0, 255] },
      { name: 'violet', rgb: [128, 0, 255] },
      { name: 'magenta', rgb: [255, 0, 255] },
    ],
    columns: 8,
    hint: [
      'These should look close to the screen and to each other. Some difference is expected: each output’s red, green, and blue are different lights.',
    ],
  },
  {
    id: 'named',
    label: 'Named colors',
    swatches: NAMED_COLORS.map(({ name, hex }) => ({ name, rgb: fromHex(hex) })),
    columns: 8,
    hint: ['Each should look like its name, on the lights and on the DMD.'],
  },
]

const SECTIONS = [
  { id: 'tuning', label: 'Tuning' },
  { id: 'palette', label: 'Palette' },
] as const
type Section = (typeof SECTIONS)[number]['id']

/**
 * Color on the machine: tuning each output so colors look as they do on screen, and choosing the game's palette. Only
 * the section shown sends to the machine.
 */
export default function ColorTab() {
  const [section, setSection] = createSignal<Section>('tuning')
  return (
    <div class="color-page">
      <div class="color-sections" role="tablist" aria-label="Section">
        <For each={SECTIONS}>
          {(s) => (
            <button
              type="button"
              role="tab"
              aria-selected={section() === s.id}
              classList={{ active: section() === s.id }}
              onClick={() => setSection(s.id)}
            >
              {s.label}
            </button>
          )}
        </For>
      </div>
      <Show when={section() === 'palette'} fallback={<Tuning />}>
        <PalettePanel />
      </Show>
    </div>
  )
}

/**
 * Test patterns for tuning each output's `ColorCorrection`, shown on the machine through its editor preview, with the
 * corrections' settings beside them. The swatches here are the reference: what each color is meant to look like.
 */
function Tuning() {
  const [patternId, setPatternId] = createSignal(PATTERNS[0].id)
  const [step, setStep] = createSignal(0)
  /** Whether the displays show only the lights' color, to match one against the other */
  const [displaysMatchLights, setDisplaysMatchLights] = createSignal(false)
  /** The correction being tuned, whose lights show the pattern, or `ALL` for every light */
  const [tuning, setTuning] = createSignal(ALL)
  /** A second correction whose lights show the same color, to tune `tuning` against, or `ALL` for none */
  const [against, setAgainst] = createSignal(ALL)

  const profiles = createMemo(() => lightsByCorrection())
  const profileNames = createMemo(
    () => [...profiles().keys()].sort((a, b) => Number(b === DEFAULT_LIGHTS) - Number(a === DEFAULT_LIGHTS) || a.localeCompare(b)),
    undefined,
    { equals: sameList },
  )
  /** The lights that show the pattern, or `null` for every light */
  const shownLights = createMemo(() =>
    tuning() === ALL ? null : [tuning(), against()].flatMap((name) => (name === ALL ? [] : (profiles().get(name) ?? []))),
  )

  const pattern = createMemo(() => PATTERNS.find((p) => p.id === patternId()) ?? PATTERNS[0])
  const current = createMemo(() => pattern().swatches[Math.min(step(), pattern().swatches.length - 1)])
  const choose = (id: string) => {
    setPatternId(id)
    setStep(0)
  }
  const move = (by: number) => {
    const count = pattern().swatches.length
    setStep((at) => (at + by + count) % count)
  }

  createEffect(() => {
    if (!machinePreviewRunning() || machine.connection !== 'connected') return
    const ron = patternScene(pattern(), current(), shownLights(), displaysMatchLights(), machine.displays)
    showOnMachine({ source: { Ron: ron }, time: 0, cycle: null, seed: 0, playing: false })
  })

  return (
    <div class="color-tab">
      <div class="color-main">
        <details class="how-to" open>
          <summary>How to tune</summary>
          <p>
            Tune each output so colors look on the machine the way they do on this screen. Press Show on machine, then work
            through the patterns in order, since each builds on the one before:
          </p>
          <ol>
            <li>Gray steps: Gamma, then Linear Segment and Minimum for the darkest steps.</li>
            <li>White and grays: the gains, then each output’s Level.</li>
            <li>The colors, to check what’s left.</li>
          </ol>
          <p>
            Each make of LED has a correction of its own, set in the game’s code. Tune the Lights correction (the LEDs given
            no other) against this screen first. Then choose each other correction under Lights, against Lights, so only
            those two light up, and tune it until the two look the same. Finish with all lights on.
          </p>
          <p>
            Hold Compare to see the difference correction makes. Settings save on the machine as they change. Copy as code
            gives a correction’s settings as code, to make them its defaults.
          </p>
        </details>

        {/* what's reached for while standing at the machine, kept in view on a phone */}
        <div class="color-controls">
          <div class="color-toolbar">
            <Show
              when={machinePreviewAvailable()}
              fallback={<p class="hint">This build can’t show patterns on the machine: it has no EditorPreviewSystem.</p>}
            >
              <button
                type="button"
                classList={{ active: machinePreviewRunning() }}
                aria-pressed={machinePreviewRunning()}
                title="Show the pattern on the machine. It only comes on while no game is running."
                onClick={() => setMachinePreview(!machinePreviewRunning())}
              >
                {machinePreviewRunning() ? 'On machine' : 'Show on machine'}
              </button>
            </Show>
            <CompareButton />
          </div>

          <div class="pattern-list" role="radiogroup" aria-label="Pattern">
            <For each={PATTERNS}>
              {(p, index) => (
                <button
                  type="button"
                  role="radio"
                  aria-checked={p.id === patternId()}
                  classList={{ active: p.id === patternId() }}
                  onClick={() => choose(p.id)}
                >
                  {index() + 1}. {p.label}
                </button>
              )}
            </For>
          </div>
          {/* the same choice in less room, in place of the buttons on a narrow screen */}
          <select class="pattern-select" aria-label="Pattern" value={patternId()} onChange={(e) => choose(e.currentTarget.value)}>
            <For each={PATTERNS}>
              {(p, index) => (
                <option value={p.id}>
                  {index() + 1}. {p.label}
                </option>
              )}
            </For>
          </select>

          <div class="profiles">
            <label>
              Lights
              <select value={tuning()} onChange={(e) => setTuning(e.currentTarget.value)}>
                <option value={ALL}>All</option>
                <For each={profileNames()}>{(name) => <option value={name}>{name}</option>}</For>
              </select>
            </label>
            <label>
              against
              <select value={against()} disabled={tuning() === ALL} onChange={(e) => setAgainst(e.currentTarget.value)}>
                <option value={ALL}>None</option>
                <For each={profileNames().filter((name) => name !== tuning())}>
                  {(name) => <option value={name}>{name}</option>}
                </For>
              </select>
            </label>
          </div>

          <div class="step">
            <button type="button" aria-label="Previous color" onClick={() => move(-1)}>
              ◀
            </button>
            <span class="current-swatch" style={{ background: css(current().rgb) }} />
            <span class="current-name">
              Lights: <strong>{current().name}</strong> <span class="mono muted">{current().rgb.join(', ')}</span>
            </span>
            <button type="button" aria-label="Next color" onClick={() => move(1)}>
              ▶
            </button>
          </div>
        </div>

        <div class="reference" style={{ 'grid-template-columns': `repeat(${pattern().columns}, minmax(0, 1fr))` }}>
          <For each={pattern().swatches}>
            {(swatch, index) => (
              <button
                type="button"
                class="swatch"
                classList={{ current: index() === step() }}
                style={{ background: css(swatch.rgb) }}
                title={`${swatch.name}: ${swatch.rgb.join(', ')}`}
                aria-label={`Show ${swatch.name} on the lights`}
                onClick={() => setStep(index())}
              />
            )}
          </For>
        </div>

        <label class="match">
          <input type="checkbox" checked={displaysMatchLights()} onChange={(e) => setDisplaysMatchLights(e.currentTarget.checked)} />
          Displays show the lights’ color
        </label>

        <div class="hint-box">
          <For each={pattern().hint}>{(line) => <p>{line}</p>}</For>
        </div>
      </div>

      <aside class="color-settings">
        <CorrectionSettings shown={tuning() === ALL ? null : [tuning(), against()]} />
      </aside>
    </div>
  )
}

/** Turns every correction off while held, for comparing with and without. The machine turns them back on at boot. */
function CompareButton() {
  const [held, setHeld] = createSignal(false)
  const available = () => CORRECTION_TOGGLE in machine.configs
  const set = (on: boolean) => {
    if (!available()) return
    sendToMachine({ type: 'SetConfig', key: CORRECTION_TOGGLE, value: { Bool: on } })
  }
  const press = () => {
    if (held()) return
    setHeld(true)
    set(false)
  }
  const release = () => {
    if (!held()) return
    setHeld(false)
    set(true)
  }
  onCleanup(release)

  return (
    <button
      type="button"
      class="compare"
      classList={{ active: held() }}
      disabled={!available()}
      title="Hold to see every output uncorrected"
      onPointerDown={(e) => {
        // a finger that drifts off the button while held doesn't let go of it
        e.currentTarget.setPointerCapture(e.pointerId)
        press()
      }}
      onPointerUp={release}
      onPointerCancel={release}
      onLostPointerCapture={release}
      // a long press on a phone would otherwise open a menu
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => e.key === ' ' && !e.repeat && press()}
      onKeyUp={(e) => e.key === ' ' && release()}
    >
      {held() ? 'Uncorrected' : 'Hold to compare'}
    </button>
  )
}

/**
 * Each correction's settings, and the DMD's, grouped by the correction's name. Sections and rows are keyed by name and
 * config key, so a changed value updates its row in place rather than building the list again. `shown` limits it to
 * those corrections, in that order, while they're being tuned.
 */
function CorrectionSettings(props: { shown: string[] | null }) {
  const groups = createMemo(() => {
    const byName = new Map<string, ConfigView[]>()
    const add = (name: string, config: ConfigView) => byName.set(name, [...(byName.get(name) ?? []), config])
    for (const config of Object.values(machine.configs)) {
      if (config.type_name.includes('color_correction::')) {
        const suffix = ` ${config.label}`
        add(config.key.endsWith(suffix) ? config.key.slice(0, -suffix.length) : config.key, config)
      } else if (DMD_SETTINGS.includes(config.key)) {
        add('DMD', config)
      }
    }
    const rank = (config: ConfigView) => {
      const at = CORRECTION_ORDER.indexOf(config.label)
      return at === -1 ? CORRECTION_ORDER.length + DMD_SETTINGS.indexOf(config.key) : at
    }
    const first = ['Lights', 'DMD']
    return new Map(
      [...byName.entries()]
        .sort(([a], [b]) => first.indexOf(b) - first.indexOf(a) || a.localeCompare(b))
        .map(([name, configs]) => [name, configs.sort((a, b) => rank(a) - rank(b)).map((config) => config.key)]),
    )
  })
  // strings, so `For` keeps each section and row while only values change
  const names = createMemo(
    () => {
      const all = [...groups().keys()]
      return props.shown ? props.shown.filter((name) => all.includes(name)) : all
    },
    undefined,
    { equals: sameList },
  )

  return (
    <>
      <Show when={CORRECTION_TOGGLE in machine.configs}>
        <SettingsGroup name="All outputs" keys={[CORRECTION_TOGGLE]} />
      </Show>
      <For each={names()} fallback={<p class="hint">No color corrections in use yet.</p>}>
        {(name) => {
          const keys = createMemo(() => groups().get(name) ?? [], undefined, { equals: sameList })
          return <SettingsGroup name={name} keys={keys()} copyable />
        }}
      </For>
    </>
  )
}

function SettingsGroup(props: { name: string; keys: string[]; copyable?: boolean }) {
  const [code, setCode] = createSignal<string | null>(null)
  const [copied, setCopied] = createSignal(false)
  const copy = () => {
    const text = correctionCode(props.name, props.keys)
    setCode(text)
    setCopied(false)
    // the clipboard is only there on a secure page (https or localhost), not on a phone reaching the machine by address
    navigator.clipboard?.writeText(text).then(
      () => setCopied(true),
      () => setCopied(false),
    )
  }

  return (
    <section class="settings-group">
      <div class="group-title">
        <h3 class="pane-title">{props.name}</h3>
        <Show when={props.copyable && props.keys.some((key) => machine.configs[key]?.type_name.includes('color_correction::'))}>
          <button type="button" class="copy-code" onClick={() => (code() ? setCode(null) : copy())}>
            {code() ? 'Hide code' : 'Copy as code'}
          </button>
        </Show>
      </div>
      <Show when={code()}>
        {(text) => (
          <div class="code-block">
            <Show when={copied()} fallback={<p class="hint">Select it to copy:</p>}>
              <p class="hint">Copied:</p>
            </Show>
            <pre class="mono">{text()}</pre>
          </div>
        )}
      </Show>
      <ol>
        <For each={props.keys}>
          {(key) => (
            <Show when={machine.configs[key]}>
              {(config) => (
                <li class="config-row">
                  <div class="about">
                    <span class="label">{config().label}</span>
                    <Show when={config().desc}>
                      <p class="desc">{config().desc}</p>
                    </Show>
                  </div>
                  <div class="control">
                    <SettingControl config={config()} />
                  </div>
                </li>
              )}
            </Show>
          )}
        </For>
      </ol>
    </section>
  )
}

/**
 * A correction's numbers as they're read: a gamma of 2.20 and a gain of 75%, where they're stored as 220 and 75 since
 * configs are whole numbers. Other settings take the Config tab's controls.
 */
function SettingControl(props: { config: ConfigView }) {
  const type = () => props.config.type_name
  return (
    <Show
      when={type().endsWith('::Hundredths') || type().endsWith('::Percent')}
      fallback={<ConfigControl config={props.config} />}
    >
      <ScaledControl config={props.config} hundredths={type().endsWith('::Hundredths')} />
    </Show>
  )
}

/** A stepper for an int config shown in hundredths (2.20) or as a percentage (75%) */
function ScaledControl(props: { config: ConfigView; hundredths: boolean }) {
  const current = () => ('Int' in props.config.value ? props.config.value.Int : 0)
  const range = () =>
    typeof props.config.domain === 'object' && 'Int' in props.config.domain
      ? props.config.domain.Int
      : { min: 0, max: 0, step: 1 }
  const shown = () => (props.hundredths ? (current() / 100).toFixed(2) : String(current()))

  return (
    <div class="stepper">
      <button type="button" aria-label="Decrease" disabled={current() <= range().min} onClick={() => stepConfig(props.config, -1)}>
        −
      </button>
      <input
        class="mono"
        type="text"
        inputmode="decimal"
        aria-label={props.config.label}
        value={shown()}
        // fires on Enter or leaving the field, not on every keystroke
        onChange={(e) => {
          const typed = Number(e.currentTarget.value.replace('%', '').trim())
          if (e.currentTarget.value.trim() !== '' && Number.isFinite(typed)) {
            setConfigInt(props.config, props.hundredths ? typed * 100 : typed)
          }
          e.currentTarget.value = shown()
        }}
      />
      <button type="button" aria-label="Increase" disabled={current() >= range().max} onClick={() => stepConfig(props.config, 1)}>
        +
      </button>
      <span class="unit">{props.hundredths ? '' : '%'}</span>
    </div>
  )
}

const sameList = (a: string[], b: string[]) => a.length === b.length && a.every((item, index) => item === b[index])

/**
 * A correction's settings as the Rust that declares it, to make them its defaults: its gamma always, and the rest only
 * where they differ from `ColorCorrection::new`'s
 */
function correctionCode(name: string, keys: string[]): string {
  const value = (label: string) => {
    const config = keys.map((key) => machine.configs[key]).find((config) => config?.label === label)
    return config && 'Int' in config.value ? config.value.Int : null
  }
  /** As a Rust float: 220 hundredths is `2.2`, 75% is `0.75` */
  const float = (hundredths: number) => {
    const text = String(hundredths / 100)
    return text.includes('.') ? text : `${text}.0`
  }
  const calls = [`.gamma(${float(value('Gamma') ?? 100)})`]
  const segment = value('Linear Segment')
  if (segment) calls.push(`.linear_segment(${float(segment)})`)
  const minimum = value('Minimum')
  if (minimum) calls.push(`.minimum(${float(minimum)})`)
  const gains = ['Red Gain', 'Green Gain', 'Blue Gain'].map(value)
  if (gains.every((gain) => gain !== null) && gains.some((gain) => gain !== 100)) {
    calls.push(`.gains(${gains.map((gain) => float(gain!)).join(', ')})`)
  } else if (gains.every((gain) => gain === null)) {
    calls.push('.brightness_only()')
  }
  const level = value('Level')
  if (level !== null && level !== 100) calls.push(`.level(${float(level)})`)
  return `ColorCorrection::new(${JSON.stringify(name)})\n  ${calls.join('\n  ')}`
}

const css = ([r, g, b]: Rgb) => `rgb(${r}, ${g}, ${b})`
const num = (value: number) => value.toFixed(3)
const solid = ([r, g, b]: Rgb) => `Solid(Fixed(${r}, ${g}, ${b}, 255))`

/**
 * The scene for a pattern: the lights on `lit` (every light, or only `lights` with the rest off), and each display with
 * every swatch in a grid, or filled with `lit` when `match` is set
 */
function patternScene(pattern: Pattern, lit: Swatch, lights: string[] | null, match: boolean, displays: DisplayView[]): string {
  const layers: string[] = []
  if (lights === null) {
    layers.push(`Lights(lights: Every, surface: Sequence, layer: (fill: (base: ${solid(lit.rgb)})))`)
  } else {
    layers.push(`Lights(lights: Every, surface: Sequence, layer: (fill: (base: ${solid([0, 0, 0])})))`)
    if (lights.length > 0) {
      const names = lights.map((name) => JSON.stringify(name)).join(', ')
      layers.push(`Lights(lights: Names([${names}]), z: 1, surface: Sequence, layer: (fill: (base: ${solid(lit.rgb)})))`)
    }
  }
  for (const display of displays) {
    const name = JSON.stringify(display.name)
    if (match) {
      layers.push(`Display(display: ${name}, layer: (fill: (base: ${solid(lit.rgb)})))`)
      continue
    }
    const rows = Math.ceil(pattern.swatches.length / pattern.columns)
    const width = display.width / pattern.columns
    const height = display.height / rows
    pattern.swatches.forEach((swatch, index) => {
      const x = ((index % pattern.columns) + 0.5) * width
      const y = (Math.floor(index / pattern.columns) + 0.5) * height
      layers.push(
        `Display(display: ${name}, layer: (fill: (base: ${solid(swatch.rgb)}), region: (base: Rect(width: Fixed(${num(width)}), height: Fixed(${num(height)})), transform: [Translate(Fixed(${num(x)}, ${num(y)}))])))`,
      )
    })
  }
  return `Scene(version: 2, layers: [${layers.join(', ')}])`
}
