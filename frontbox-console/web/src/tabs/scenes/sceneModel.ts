import { fontPixelSize } from '../../state/contentFonts'
import { imageGenerator } from '../../state/imageGenerators'
import { shapeGenerator } from '../../state/shapeGenerators'
import type { GeneratorSettingInfo } from '../../types/generated/GeneratorSettingInfo'
import { contentImageInfo } from '../../state/contentImages'
import type { Behind } from '../../types/generated/Behind'
import type { Color } from '../../types/generated/Color'
import type { ColorAdjust } from '../../types/generated/ColorAdjust'
import type { Curve } from '../../types/generated/Curve'
import type { FillNode } from '../../types/generated/FillNode'
import type { ImageInfo } from '../../types/generated/ImageInfo'
import type { Key } from '../../types/generated/Key'
import type { Layer } from '../../types/generated/Layer'
import type { NamedValue } from '../../types/generated/NamedValue'
import type { Modulator } from '../../types/generated/Modulator'
import type { NodeRef } from '../../types/generated/NodeRef'
import type { Prop } from '../../types/generated/Prop'
import type { Pick } from '../../types/generated/Pick'
import type { Random } from '../../types/generated/Random'
import type { GraphMask } from '../../types/generated/GraphMask'
import type { LightLayer } from '../../types/generated/LightLayer'
import type { Scene as SceneFile } from '../../types/generated/Scene'
import type { SceneLayer as SceneFileLayer } from '../../types/generated/SceneLayer'
import type { SceneSource } from '../../types/generated/SceneSource'
import type { ShapeAdjust } from '../../types/generated/ShapeAdjust'
import type { ShapeNode } from '../../types/generated/ShapeNode'
import type { SoundLayer } from '../../types/generated/SoundLayer'
import type { Speed } from '../../types/generated/Speed'
import type { Stop } from '../../types/generated/Stop'
import type { Spread } from '../../types/generated/Spread'
import type { Sweep } from '../../types/generated/Sweep'
import type { TextSource } from '../../types/generated/TextSource'
import type { Timing } from '../../types/generated/Timing'
import type { Keyframes } from '../../types/generated/Keyframes'
import type { Value } from '../../types/generated/Value'
import type { VisitResponse } from '../../types/generated/VisitResponse'
import type { Transform } from '../../types/generated/Transform'
import type { Traversal } from '../../types/generated/Traversal'
import type { TraversalAlgorithm } from '../../types/generated/TraversalAlgorithm'
import type { Waveform } from '../../types/generated/Waveform'
import { curveHeight } from './curves'

export type Vec2 = [number, number]

type Shape = NonNullable<Layer['region']>

/** The size of what a layer is being edited for, in that device's units. A `Sequence` has none. */
export type Surface = Vec2 | null

/** Says what a layer is measured against, as a scene's layers can each be on something different */
export type LayerSurfaces = (layer: SceneLayer) => Surface

/** What a `Prop` can hold */
export type SceneValue = number | Vec2 | Color | boolean

/** The span a slider covers. The number box next to it can go past this. */
export type Range = {
  min: number
  max: number
  step: number
  /** Where a new random spread ends, for when that isn't `max` */
  spreadEnd?: number
  /** What double clicking the slider's handle resets it to. Without one, there's no value to go back to. */
  rest?: number
}

/** Times are kept to this, in seconds, as a key at 0.4183 is only ever an accident of the mouse */
export const TIME_STEP = 0.01

export const snap = (seconds: number) => Math.round(seconds / TIME_STEP) * TIME_STEP

/** The beats a bar is counted in, on the timeline of a scene that keeps time with the music */
export const BEATS_PER_BAR = 4

/** How finely times snap in a scene that keeps time with the music: to a sixteenth note, a quarter of a beat */
const BEAT_STEP = 1 / 4

/** The tempo a scene is first given when it's made to keep time with the music without a track to take one from */
export const DEFAULT_TEMPO = 120

/** Seconds a beat lasts in a scene that keeps time with the music, at the tempo it's written at. `undefined` for one that doesn't. */
export function beatSeconds(scene: Scene): number | undefined {
  const tempo = scene.timing?.tempo
  return tempo && tempo > 0 ? 60 / tempo : undefined
}

/**
 * `seconds` snapped to where times are kept: a sixteenth note in a scene that keeps time with the music, so a key put
 * near a beat lands on it, or else [`TIME_STEP`]
 */
export function snapIn(scene: Scene, seconds: number): number {
  const beat = beatSeconds(scene)
  if (beat === undefined) return snap(seconds)
  const step = beat * BEAT_STEP
  // kept to a few places, as a beat at most tempos doesn't come to a round number of seconds
  return Number((Math.round(seconds / step) * step).toFixed(5))
}

/**
 * A count of beats as bar and beat, both from 1, as music is counted: beat 5 is `2.1`. Partway through a beat, the
 * sixteenth it's on is a third part, so a quarter of a beat past `2.1` is `2.1.2`.
 */
export function barAndBeat(beats: number): string {
  const sixteenths = Math.floor(beats / BEAT_STEP + 1e-6)
  const perBeat = 1 / BEAT_STEP
  const whole = Math.floor(sixteenths / perBeat)
  const bar = `${Math.floor(whole / BEATS_PER_BAR) + 1}.${(whole % BEATS_PER_BAR) + 1}`
  const sixteenth = sixteenths % perBeat
  return sixteenth === 0 ? bar : `${bar}.${sixteenth + 1}`
}

/** A moment on the timeline as it's shown: bar and beat in a scene that keeps time with the music, or seconds */
export function timeLabel(scene: Scene, seconds: number): string {
  const beat = beatSeconds(scene)
  return beat === undefined ? `${seconds.toFixed(2)} s` : barAndBeat(seconds / beat)
}

/** A stretch of the timeline as it's shown: beats in a scene that keeps time with the music, or seconds */
export function spanLabel(scene: Scene, seconds: number): string {
  const beat = beatSeconds(scene)
  if (beat === undefined) return `${seconds.toFixed(2)} s`
  const beats = Number((seconds / beat).toFixed(2))
  return beats === 1 ? '1 beat' : `${beats} beats`
}

/** A range for each axis. A plain number uses the first. */
export type Ranges = [Range, Range]

/** Which space a transform moves things in: a shape's is the viewport, a fill's is its unit box */
export type TransformSpace = 'shape' | 'fill'

/**
 * A place in the scene that can be read and replaced. Fields take a lens rather than a value and a callback so that
 * an editor can be handed any part of the scene and doesn't need to know where it sits.
 *
 * A lens into a place that's gone, such as a solid's color once the fill is noise, reads `undefined` rather than
 * throwing. Its field can still be on show for a moment before it's taken down, and reads it in that moment.
 */
export type Lens<T> = {
  get(): T
  set(value: T): void
}

type KeysOf<T> = T extends object ? keyof T : never
type VariantOf<T, K extends PropertyKey> = T extends Record<K, infer V> ? V : never

export function field<T, K extends keyof T>(lens: Lens<T>, key: K): Lens<T[K]> {
  return {
    get: () => lens.get()?.[key] as T[K],
    set: (value) => lens.set({ ...lens.get(), [key]: value }),
  }
}

export function item<T>(lens: Lens<T[]>, index: number): Lens<T> {
  return {
    get: () => lens.get()?.[index] as T,
    set: (value) => lens.set(lens.get().map((existing, i) => (i === index ? value : existing))),
  }
}

/** A list the format leaves out when it's empty */
export function orEmpty<T>(lens: Lens<T[] | undefined>): Lens<T[]> {
  return { get: () => lens.get() ?? [], set: lens.set }
}

/** A value the format can leave out, which reads as `fallback` until it's set */
export function orElse<T>(lens: Lens<T | undefined>, fallback: T): Lens<T> {
  return { get: () => lens.get() ?? fallback, set: lens.set }
}

/** What's inside an enum variant. Only for use while the enum is that variant. */
export function variant<T, K extends KeysOf<T>>(lens: Lens<T>, key: K): Lens<VariantOf<T, K>> {
  return {
    get: () => (lens.get() as Record<K, VariantOf<T, K>> | undefined)?.[key] as VariantOf<T, K>,
    set: (value) => lens.set({ [key]: value } as T),
  }
}

export function removed<T>(list: T[], index: number): T[] {
  return list.filter((_, i) => i !== index)
}

export function moved<T>(list: T[], index: number, by: number): T[] {
  const next = [...list]
  next.splice(index + by, 0, ...next.splice(index, 1))
  return next
}

/** The value a variable holds, as `Value` tags each kind */
export function wrapValue(value: SceneValue): Value {
  if (typeof value === 'boolean') return { Bool: value }
  if (typeof value === 'number') return { Float: value }
  return value.length === 2 ? { Vec2: value } : { Color: value }
}

/** A variable a prop can read, which is any but text, or one pointing at a named value */
export type PropValue = Exclude<Value, { Text: string } | { Value: string }>

export function unwrapValue(value: PropValue): SceneValue {
  if ('Float' in value) return value.Float
  if ('Int' in value) return value.Int
  if ('Bool' in value) return value.Bool
  return 'Vec2' in value ? value.Vec2 : value.Color
}

/** Whether a value of kind `given` can feed a prop of kind `kind`. A number prop reads an `Int`, and true or false reads any number. */
function kindReads(kind: string, given: string) {
  return given === kind || (kind === 'Float' && given === 'Int') || (kind === 'Bool' && (given === 'Float' || given === 'Int'))
}

/** `value` as a prop holding values like `like` takes it: a number is true from 0.5 up, as on the machine */
function asLike<T extends SceneValue>(value: SceneValue, like: T): T {
  if (typeof like === 'boolean' && typeof value === 'number') return (value >= 0.5) as T
  return value as T
}

/**
 * Whether a variable can feed a prop holding values like `like`. A variable of the wrong type gives the type's default. A
 * number prop reads an `Int` too, and true or false reads any number.
 */
export function variableFits(variable: Value | undefined, like: SceneValue): variable is PropValue {
  if (variable === undefined) return false
  return kindReads(Object.keys(wrapValue(like))[0], Object.keys(variable)[0])
}

/** Whether a variable a prop holding values like `like` reads is that type, following one that points at a named value */
export function variableReads(scene: Scene, name: string, like: SceneValue): boolean {
  const variable = scene.variables?.[name]
  if (variable === undefined || !('Value' in variable)) return variableFits(variable, like)
  const named = scene.values?.[variable.Value]
  if (named === undefined) return false
  return kindReads(Object.keys(wrapValue(like))[0], Object.keys(named)[0])
}

/** A named value as a prop, for one a prop can read, which is any but text */
export function namedProp(named: NamedValue | undefined): Prop<SceneValue> | undefined {
  if (named === undefined || 'Text' in named) return undefined
  if ('Int' in named) return { Fixed: named.Int }
  if ('Float' in named) return named.Float
  if ('Bool' in named) return named.Bool
  return 'Vec2' in named ? named.Vec2 : named.Color
}

/** The kinds of named value, as `NamedValue` tags them */
export type NamedValueKind = 'Color' | 'Float' | 'Vec2' | 'Int' | 'Text' | 'Bool'
export const NAMED_VALUE_KINDS: NamedValueKind[] = ['Color', 'Float', 'Vec2', 'Int', 'Text', 'Bool']

/** A named value of `kind`, before it's been given one */
export function newNamedValue(kind: NamedValueKind): NamedValue {
  if (kind === 'Color') return { Color: { Fixed: [255, 255, 255, 255] } }
  if (kind === 'Float') return { Float: { Fixed: 0 } }
  if (kind === 'Vec2') return { Vec2: { Fixed: [0, 0] } }
  if (kind === 'Bool') return { Bool: { Fixed: true } }
  return kind === 'Int' ? { Int: 0 } : { Text: '' }
}

/** A kind of named value that's a prop, which can be keyframed or moved in a wave */
export type DrawnValueKind = Exclude<NamedValueKind, 'Int' | 'Text'>

/** What a prop of each kind of named value starts at with nothing to go on */
export const NAMED_VALUE_FALLBACKS: Record<DrawnValueKind, SceneValue> = { Color: [0, 0, 0, 0], Float: 0, Vec2: [0, 0], Bool: true }

/** `base`, or `base_2` and so on if `taken` says it's taken */
function freshName(base: string, taken: (name: string) => boolean) {
  if (!taken(base)) return base
  let n = 2
  while (taken(`${base}_${n}`)) n++
  return `${base}_${n}`
}

/** A scene with a new named value of `kind` */
export function withNewValue(scene: Scene, kind: NamedValueKind): Scene {
  const name = freshName('value', (name) => scene.values?.[name] !== undefined)
  return { ...scene, values: { ...scene.values, [name]: newNamedValue(kind) } }
}

/** `record` with the key `from` renamed `to`, in the same place */
function renamedKey<T>(record: Record<string, T>, from: string, to: string): Record<string, T> {
  return Object.fromEntries(Object.entries(record).map(([key, value]) => [key === from ? to : key, value]))
}

/** A scene with a named value renamed, and the variables pointing at it following. A name that's taken or empty is refused. */
export function withValueRenamed(scene: Scene, from: string, to: string): Scene {
  if (to === '' || scene.values?.[to] !== undefined) return scene
  const variables = Object.fromEntries(
    Object.entries(scene.variables ?? {}).map(([name, value]) => [name, 'Value' in value && value.Value === from ? { Value: to } : value]),
  )
  return { ...scene, values: renamedKey(scene.values ?? {}, from, to), variables }
}

/** What a named value shows, as a variable's own value */
export function ownValue(scene: Scene, named: NamedValue): Value {
  if ('Int' in named) return { Int: named.Int }
  if ('Text' in named) return { Text: named.Text }
  const fallback: SceneValue = 'Float' in named ? 0 : 'Vec2' in named ? [0, 0] : 'Bool' in named ? true : [0, 0, 0, 0]
  return wrapValue(startingValue(namedProp(named)!, scene, fallback))
}

/** A scene without a named value. A variable that pointed at it keeps what it showed, as a value of its own. */
export function withoutValue(scene: Scene, name: string): Scene {
  const { [name]: removed, ...values } = scene.values ?? {}
  const kept = (value: Value): Value => ('Value' in value && value.Value === name && removed !== undefined ? ownValue(scene, removed) : value)
  const variables = Object.fromEntries(Object.entries(scene.variables ?? {}).map(([variable, value]) => [variable, kept(value)]))
  return { ...scene, values, variables }
}

/** A modulator before it's been changed: one linear rise per cycle */
export const newModulator = (): Modulator => ({ waveform: { attack: 'Linear' }, rate: 1 })

/** `Modulator 1`, or the next number the scene hasn't used */
function freshModulatorName(scene: Scene) {
  let n = 1
  while (scene.modulators?.[`Modulator ${n}`] !== undefined) n++
  return `Modulator ${n}`
}

/** A scene with a new modulator, and the name it was given */
export function withNewModulator(scene: Scene, modulator = newModulator()): [Scene, string] {
  const name = freshModulatorName(scene)
  return [{ ...scene, modulators: { ...scene.modulators, [name]: modulator } }, name]
}

/** The props in a scene moving by modulator `name`, phases and named values included */
function modulatorUsers(scene: Lens<Scene>, name: string) {
  return propUses(scene).filter(({ lens }) => {
    const prop = lens.get()
    return 'Modulated' in prop && prop.Modulated.modulator === name
  })
}

/** How many props move by modulator `name` */
export const modulatorUseCount = (scene: Scene, name: string) => modulatorUsers(reading(scene), name).length

/** A scene with a modulator renamed, and the props moving by it following. A name that's taken or empty is refused. */
export function withModulatorRenamed(scene: Scene, from: string, to: string): Scene {
  if (to === '' || scene.modulators?.[to] !== undefined) return scene
  let renamed: Scene = { ...scene, modulators: renamedKey(scene.modulators ?? {}, from, to) }
  const editing: Lens<Scene> = { get: () => renamed, set: (next) => (renamed = next) }
  for (const { lens } of modulatorUsers(editing, from)) {
    const prop = lens.get() as Extract<Prop<SceneValue>, { Modulated: unknown }>
    lens.set({ Modulated: { ...prop.Modulated, modulator: to } })
  }
  return renamed
}

/** A scene without a modulator. Props that moved by it keep its name, and read as zero until they're given another. */
export function withoutModulator(scene: Scene, name: string): Scene {
  return { ...scene, modulators: Object.fromEntries(Object.entries(scene.modulators ?? {}).filter(([key]) => key !== name)) }
}

/** Whether a random prop holding values like `like` can pick from a spread. One of the wrong type gives the type's default. */
export function spreadFits(spread: Spread, like: SceneValue) {
  const kind = Object.keys(wrapValue(like))[0]
  if ('Pool' in spread) return spread.Pool.length > 0 && spread.Pool.every((value) => kindReads(kind, Object.keys(value)[0]))
  return kindReads(kind, Object.keys(spread)[0])
}

/** The value of a pool at `height`, from its first at 0 to its last at 1, as `Spread::sample` in frontbox-gfx has it */
function poolAt(pool: Value[], height: number): Value | undefined {
  return pool[Math.max(0, Math.min(Math.floor(height * pool.length), pool.length - 1))]
}

/**
 * A pool to switch a range to: its two ends, or for a color three hues across it, as the ends of a full turn are the
 * same red. A number stays within its range, which a spread can go one past.
 */
export function poolOf(spread: Spread, like: SceneValue, [x]: Ranges): Spread {
  if ('Pool' in spread) return spread
  const heights = 'Color' in spread ? [0, 1 / 3, 2 / 3] : [0, 1]
  const at = (height: number) => {
    const value = spreadAt(spread, height)
    return asLike(typeof value === 'number' ? Math.min(value, x.max) : value, like)
  }
  return { Pool: heights.map((height) => wrapValue(at(height))) }
}

/** The fully saturated, fully bright, opaque color at a hue in degrees */
function hueColor(hue: number): Color {
  const channel = (n: number) => {
    const k = (((n + hue / 60) % 6) + 6) % 6
    return Math.round(255 * (1 - Math.max(0, Math.min(k, 4 - k, 1))))
  }
  return [channel(5), channel(3), channel(1), 255]
}

/**
 * What a spread comes to at `height`, from its low end at 0 to its high end at 1, as `Spread::sample` in frontbox-gfx has
 * it. A pool has to fit, as `spreadFits` checks.
 */
function spreadAt(spread: Spread, height: number): SceneValue {
  const at = ([low, high]: [number, number]) => low + (high - low) * height
  if ('Pool' in spread) return unwrapValue(poolAt(spread.Pool, height) as PropValue)
  if ('Float' in spread) return at(spread.Float)
  if ('Vec2' in spread) return [at(spread.Vec2.x), at(spread.Vec2.y)]
  return hueColor(at(spread.Color.hue))
}

/** An waveform's height at `position` through its wave, 0 to 1, as `Waveform::sample` in frontbox-gfx has it */
export function waveformHeight({ attack, decay }: Waveform, position: number): number {
  if (!decay) return curveHeight(attack, position)
  return position < 0.5 ? curveHeight(attack, position * 2) : curveHeight(decay, position * 2 - 1)
}

/** Where in its modulator's wave a modulated prop is, 0 to 1, at `cycles` into the scene (counting the ones already played), with its phase at `phase` then */
export function wavePosition(modulator: Modulator, phase: number, cycles: number, duration: number) {
  const position = (cycles * wavesPerCycle(modulator, duration) + phase) % 1
  return position < 0 ? position + 1 : position
}

/** The tempo a modulator synced to beats keeps without music, as `UNSYNCED_BPM` in frontbox-gfx has it */
const UNSYNCED_BPM = 120

/**
 * How many of a modulator's waves go by in a cycle `duration` seconds long. One synced to beats keeps time with the
 * music on the machine, so here it's shown at the tempo it keeps without any.
 */
export function wavesPerCycle({ rate, beats }: Modulator, duration: number) {
  return beats === undefined ? rate : (duration * UNSYNCED_BPM) / 60 / beats
}

/** The widest spread for a prop holding values like `like`: for a color, every hue */
export function fullSpread(like: SceneValue, [x, y]: Ranges): Spread {
  // half the range is true
  if (typeof like === 'boolean') return { Float: [0, 1] }
  if (typeof like === 'number') return { Float: [x.min, x.spreadEnd ?? x.max] }
  if (like.length === 2) return { Vec2: { x: [x.min, x.max], y: [y.min, y.max] } }
  return { Color: { hue: [HUE.min, HUE.max] } }
}

/** The value a prop shows with no game running: the variable's default, a track's first key, the middle of a spread, where a wave starts, where a path was moved to, a visit response at rest, or an envelope at rest */
export function startingValue<T extends SceneValue>(prop: Prop<T>, scene: Scene, fallback: T, depth = 0): T {
  if ('Fixed' in prop) return prop.Fixed
  if ('Visit' in prop) return prop.Visit.from
  if ('Keyframes' in prop) return prop.Keyframes.keys[0]?.value ?? fallback
  if ('Random' in prop) return spreadFits(prop.Random.spread, fallback) ? asLike(spreadAt(prop.Random.spread, 0.5), fallback) : fallback
  if ('Modulated' in prop) {
    const { spread, modulator: name, phase } = prop.Modulated
    const modulator = scene.modulators?.[name]
    if (!modulator || !spreadFits(spread, fallback)) return fallback
    const position = wavePosition(modulator, startingValue(phase, scene, 0), 0, 0)
    return asLike(spreadAt(spread, waveformHeight(modulator.waveform, position)), fallback)
  }
  // an envelope rests at the low end of its spread, where its sound is silent
  if ('ExternalEnvelope' in prop) return spreadFits(prop.ExternalEnvelope.spread, fallback) ? asLike(spreadAt(prop.ExternalEnvelope.spread, 0), fallback) : fallback
  // where the region it follows is moved to, which for a shape around its own middle is its middle
  if ('Sweep' in prop) {
    const moved = followedRegion(scene, prop.Sweep.layer)?.transform?.find((transform) => 'Translate' in transform)
    return moved && 'Translate' in moved && depth < MAX_VALUE_DEPTH ? (startingValue(moved.Translate, scene, fallback as Vec2, depth + 1) as T) : fallback
  }
  const variable = scene.variables?.[prop.Variable]
  // values that point at each other stop, as they do on the machine
  if (variable !== undefined && 'Value' in variable) {
    const named = namedProp(scene.values?.[variable.Value])
    return named && depth < MAX_VALUE_DEPTH && variableReads(scene, prop.Variable, fallback) ? startingValue(named as Prop<T>, scene, fallback, depth + 1) : fallback
  }
  return variableFits(variable, fallback) ? (unwrapValue(variable) as T) : fallback
}

/** How many named values deep a variable resolves, as on the machine */
const MAX_VALUE_DEPTH = 8

/** `base`, or `base_2` and so on if a variable already has that name */
export function freshVariableName(scene: Scene, base: string) {
  const taken = (name: string) => scene.variables?.[name] !== undefined
  if (!taken(base)) return base
  let n = 2
  while (taken(`${base}_${n}`)) n++
  return `${base}_${n}`
}

/** The points of a shape made of them, which is none for the others */
export function shapePoints(base: ShapeNode): Prop<Vec2>[] {
  if ('Polygon' in base) return base.Polygon.points
  if ('Polyline' in base) return base.Polyline.points
  return 'Bezier' in base ? base.Bezier.points.map(({ point }) => point) : []
}

/**
 * Whether a shape is a line that stops at its last point, and not an edge that comes back around to its first. A
 * generated shape is one when its generator draws lines.
 */
export const isOpen = (base: ShapeNode) =>
  'Polyline' in base || 'Bezier' in base || 'Spiral' in base || 'Wave' in base || ('External' in base && (shapeGenerator(base.External.generator)?.draws_lines ?? false))

/**
 * The region a sweep follows: the first drawn layer's by that name, as on the machine, which also says it's an error for
 * more than one to have it
 */
export function followedRegion(scene: Scene, name: string) {
  return scene.layers.find((layer) => layer.name === name)?.region
}

/** Whether two layers are drawn on the same thing, so that one's numbers mean what the other's do, as a sweep's path has to be */
export function drawnOnSame(a: SceneLayer, b: SceneLayer) {
  if (a.display !== undefined || b.display !== undefined) return a.display === b.display
  return layerPlane(a) === layerPlane(b)
}

/**
 * The layers a sweep in the layer at `index` can follow: others with a region, on the same thing. Any layer for `null`.
 * A generated shape is left out when its generator has no path, as a scene sweeping along one fails to load. One the
 * app doesn't have stays in, as there's no telling.
 */
export function sweepPaths(scene: Scene, index: number | null) {
  const own = index === null ? undefined : scene.layers[index]
  const hasPath = ({ base }: Shape) => typeof base !== 'object' || !('External' in base) || (shapeGenerator(base.External.generator)?.has_path ?? true)
  return scene.layers.flatMap((layer, at) => (at !== index && layer.region && hasPath(layer.region) && (!own || drawnOnSame(own, layer)) ? [at] : []))
}

/**
 * A scene whose layer at `index` has a name only it has, for a sweep to follow it by, and that name. A layer keeps a name
 * no other has, and one without, or with one another has too, is named what it's called, unlike any other.
 */
export function withLayerNamed(scene: Scene, index: number): [Scene, string] {
  const layer = scene.layers[index]
  const taken = (name: string) => scene.layers.some((other, at) => at !== index && other.name === name)
  if (layer.name !== undefined && !taken(layer.name)) return [scene, layer.name]
  const name = freshName(layerLabel({ ...layer, name: undefined }, index), taken)
  return [{ ...scene, layers: scene.layers.map((other, at) => (at === index ? { ...other, name } : other)) }, name]
}

/**
 * A scene with a new layer to be a path, drawn on the same thing as the layer at `index`: a circle around `center` big
 * enough to see in `ranges`, which isn't visible, as it's only there to be followed. It goes on top, so that no layer
 * moves from where it was, and gives its name.
 */
export function withNewPath(scene: Scene, index: number, center: Vec2, [x, y]: Ranges): [Scene, string] {
  const name = freshName('Path', (taken) => scene.layers.some((layer) => layer.name === taken))
  const { lights, surface, display, z } = scene.layers[index]
  const reach = Math.min(x.max - x.min, y.max - y.min) / 4
  const path: SceneLayer = {
    name,
    visible: { Fixed: false },
    fill: { base: { Solid: { Fixed: [255, 255, 255, 255] } } },
    region: { base: { Circle: { radius: { Fixed: reach } } }, transform: [{ Translate: { Fixed: center } }] },
    ...(display !== undefined ? { display } : { lights, surface }),
    z,
  }
  return [{ ...scene, layers: [...scene.layers, path] }, name]
}

/** Once around the region of layer `layer` over a scene's length */
export function newSweep(layer: string, duration: number): Sweep {
  return { layer, position: lap(duration) }
}

/** The sweeps in a scene that follow layer `name` */
function sweepsAlong(scene: Lens<Scene>, name: string) {
  return propUses(scene).filter(({ lens }) => {
    const prop = lens.get()
    return 'Sweep' in prop && prop.Sweep.layer === name
  })
}

/**
 * A scene with its layer at `index` renamed `to`, or left unnamed for `undefined`, and the sweeps following it following.
 * Sweeps keep following the old name when it's taken away, when another layer has it too, or when `to` is another
 * layer's name, as there's then no saying which they mean.
 */
export function withLayerRenamed(scene: Scene, index: number, to: string | undefined): Scene {
  const from = scene.layers[index].name
  let renamed: Scene = { ...scene, layers: scene.layers.map((layer, at) => (at === index ? { ...layer, name: to } : layer)) }
  const others = scene.layers.filter((_, at) => at !== index)
  if (from === undefined || to === undefined || from === to || others.some(({ name }) => name === from || name === to)) return renamed
  const editing: Lens<Scene> = { get: () => renamed, set: (next) => (renamed = next) }
  for (const { lens } of sweepsAlong(editing, from)) {
    const prop = lens.get() as Extract<Prop<SceneValue>, { Sweep: unknown }>
    lens.set({ Sweep: { ...prop.Sweep, layer: to } })
  }
  // and the parts of the layers over it that go behind it
  const layers = renamed.layers.map((layer, at) =>
    at > index && layer.behind?.some(({ under }) => 'Layer' in under && under.Layer === from) ? { ...layer, behind: layer.behind.map((behind) => ('Layer' in behind.under && behind.under.Layer === from ? { ...behind, under: { Layer: to } } : behind)) } : layer,
  )
  return { ...renamed, layers }
}

/**
 * The names of the layers a part of the layer at `index` can go behind, nearest first: those under it on the same
 * thing at the same z, which have to have a name to be gone behind by
 */
export function layersUnder(scene: Scene, index: number): string[] {
  const over = scene.layers[index]
  if (!over) return []
  const under = scene.layers.slice(0, index).filter((layer) => layerPlace(layer) === layerPlace(over) && (layer.z ?? 0) === (over.z ?? 0))
  const names = under.flatMap(({ name }) => (name === undefined ? [] : [name])).reverse()
  return [...new Set(names)]
}

/**
 * A scene whose layer at `index` goes behind something wherever `area` covers: the nearest named layer under it, or
 * with none, everything above the z under its own, which is where another scene's layers can be
 */
export function withBehind(scene: Scene, index: number, area: Behind['area']): Scene {
  const [nearest] = layersUnder(scene, index)
  const under = (layer: SceneLayer): Behind['under'] => (nearest === undefined ? { Z: (layer.z ?? 0) - 1 } : { Layer: nearest })
  return { ...scene, layers: scene.layers.map((layer, at) => (at === index ? { ...layer, behind: [...(layer.behind ?? []), { under: under(layer), area }] } : layer)) }
}

/** From 0 to 1 over `duration` seconds, once */
const lap = (duration: number): Prop<number> => ({
  Keyframes: {
    keys: [
      { at: 0, value: 0, curve: 'Linear' },
      { at: duration, value: 1, curve: 'Linear' },
    ],
    cycle: 'Once',
  },
})

/** Whether a scene plays more than once, which gives its first moment something to come from and its last somewhere to go */
export function repeats(scene: Scene) {
  const cycle = scene.timing?.cycle
  return cycle === 'Forever' || (typeof cycle === 'object' && cycle.Times > 1)
}

/** How many times a scene's cycle plays */
export function cycleCount({ cycle }: Timing) {
  return cycle === 'Once' ? 1 : cycle === 'Forever' ? Infinity : cycle.Times
}

/** Whether a scene's cycles differ from each other, which only random picks and waves that don't fit a cycle a whole number of times can make them do */
export function changesEachCycle(scene: Scene) {
  return (
    repeats(scene) &&
    propUses(reading(scene)).some(({ lens }) => {
      const prop = lens.get()
      return 'Random' in prop || ('Modulated' in prop && changesWave(scene.modulators?.[prop.Modulated.modulator], scene.timing?.duration ?? 0))
    })
  )
}

/**
 * Whether a modulator's wave is somewhere else at the start of each cycle: one that doesn't go by a whole number of times
 * a cycle, or one synced to the music's beats, which are nothing to do with the scene's cycle
 */
function changesWave(modulator: Modulator | undefined, duration: number) {
  if (!modulator) return false
  return modulator.beats !== undefined || !Number.isInteger(wavesPerCycle(modulator, duration))
}

/**
 * The timing the scene being edited had before its last track went, which took the timing with it. It isn't the file's,
 * and only comes back as the scene needs a timing again, so a track taken away and put back keeps its length, repeats,
 * and tempo.
 */
let droppedTiming: Timing | null = null

/** Starts editing a scene with no timing kept from another */
export function forgetDroppedTiming() {
  droppedTiming = null
}

/**
 * Scene with a timing, which it needs before it can have keyframes: the one it had before its last track went, or else a
 * new one `duration` long that repeats
 */
export function withTiming(scene: Scene, duration = 1): Scene {
  if (scene.timing) return scene
  return { ...scene, timing: droppedTiming ?? { duration, cycle: 'Forever' } }
}

/** How long an image takes to play on the timeline, if its file says */
export const imageLength = ({ duration }: ImageInfo) => snap(duration) || undefined

/**
 * A track that plays an animated image once at the speed its file says, or as fast as it takes to end with the timeline.
 * It goes up to the frame count rather than the last frame, as that gives every frame the same time.
 */
export function framesTrack(info: ImageInfo, { duration }: Timing): Prop<number> {
  const end = Math.min(imageLength(info) ?? duration, duration)
  const keys: Key<number>[] = [
    { at: 0, value: 0, curve: 'Linear' },
    { at: end, value: info.frames, curve: 'Linear' },
  ]
  return { Keyframes: { keys, cycle: 'Once' } }
}

/** Scene with a variable added or changed */
export function withVariable(scene: Scene, name: string, value: SceneValue): Scene {
  return withVariableValue(scene, name, wrapValue(value))
}

/** `withVariable` for a value of any type, such as text */
export function withVariableValue(scene: Scene, name: string, value: Value): Scene {
  return { ...scene, variables: { ...scene.variables, [name]: value } }
}

/** The plane an `Area` layer covers, which is `null` for a `Sequence` or a display's layer */
export function layerPlane({ surface }: SceneLayer) {
  return surface === undefined || surface === 'Sequence' ? null : surface.Area
}

/** Where an algorithm that goes to a node is going, which is `null` for the others */
export function traversalTarget(algorithm: Lens<TraversalAlgorithm>): Lens<NodeRef> | null {
  const current = algorithm.get()
  if (typeof current === 'string') return null
  const [[kind, settings]] = Object.entries(current)
  // the wandering algorithms have settings too, but nowhere to go
  if (!('to' in settings)) return null
  const now = () => Object.values(algorithm.get())[0] as { to: NodeRef }
  return {
    get: () => now().to,
    set: (to) => algorithm.set({ [kind]: { ...now(), to } } as TraversalAlgorithm),
  }
}

/** The names of a layer's traversals, which is what a visit response or a fit refers to them by */
export const traversalNames = (layer: SceneLayer | undefined) => layer?.graph?.traversals.map(({ name }) => name) ?? []

/** `base`, or `base_2` and so on if one of the layer's traversals already has that name */
export function freshTraversalName(layer: SceneLayer, base: string) {
  const taken = new Set(traversalNames(layer))
  if (!taken.has(base)) return base
  let n = 2
  while (taken.has(`${base}_${n}`)) n++
  return `${base}_${n}`
}

/**
 * What a layer draws on, as one string so a dropdown can offer them all: `Sequence` for lights in order, `Area:<plane>`
 * for lights where they are on a plane, or `Display:<display>`
 */
export type LayerPlace = 'Sequence' | `Area:${string}` | `Display:${string}`

export function layerPlace(layer: SceneLayer): LayerPlace {
  if (layer.display !== undefined) return `Display:${layer.display}`
  const plane = layerPlane(layer)
  return plane === null ? 'Sequence' : `Area:${plane}`
}

/** The display a place is, which is `null` for lights */
export const placeDisplay = (place: LayerPlace) => (place.startsWith('Display:') ? place.slice('Display:'.length) : null)

/**
 * Where a new layer on `place` goes: at the z of the last layer there, so that stacking is the easy thing to do. A layer
 * on lights starts on every light.
 */
export function newLayerPlace(scene: Scene, place: LayerPlace): Omit<SceneLayer, keyof Layer> {
  const display = placeDisplay(place)
  if (display !== null) return { display, z: scene.layers.findLast((layer) => layer.display === display)?.z }
  const under = scene.layers.findLast((layer) => layer.display === undefined)
  return { lights: 'Every', z: under?.z, surface: place === 'Sequence' ? 'Sequence' : { Area: place.slice('Area:'.length) } }
}

/** What code can do with a scene's lights: nothing as it can't play yet, replace them all, or leave them as they are */
export function lightsCase(scene: Scene) {
  const layers = scene.layers.filter((layer) => layer.display === undefined)
  if (layers.some((layer) => layer.lights === undefined)) return 'None'
  const lights = new Set(layers.map((layer) => JSON.stringify(layer.lights)))
  return lights.size <= 1 ? 'Replaceable' : 'Fixed'
}

type PropLens = Lens<Prop<SceneValue>>

/** The layer open in the config */
export type Selection = { layer: number }

/** The region of what's selected, if it has one */
export function selectedShape(scene: Scene | null | undefined, { layer }: Selection) {
  return scene?.layers[layer]?.region
}

/** Where to change the region of what's selected, which has to have one */
export function selectedShapeLens(scene: Lens<Scene>, { layer }: Selection) {
  return field(item(field(scene, 'layers'), layer), 'region') as Lens<Shape>
}

/** Every prop in a scene: where it is, which layer it's in, what to call it, and the ranges its sliders use */
function propUses(scene: Lens<Scene>, surfaces: LayerSurfaces = () => null) {
  const uses: { lens: PropLens; layer: number | null; label: string; ranges: Ranges }[] = []
  // `null` for a sound layer, which isn't among the drawn layers
  let layerIndex: number | null = 0
  let surface: Surface = null
  const use = (lens: unknown, label: string, ranges: Ranges) => {
    uses.push({ lens: lens as PropLens, layer: layerIndex, label, ranges })
    const prop = (lens as PropLens).get()
    if ('Sweep' in prop) use(field(variant(lens as PropLens, 'Sweep'), 'position'), `${label} · Position`, both(UNIT))
    if ('Modulated' in prop) use(field(variant(lens as PropLens, 'Modulated'), 'phase'), `${label} · Phase`, both(UNIT))
  }

  const transforms = (transform: Lens<Transform[]>, label: string, space: TransformSpace) => {
    transform.get().forEach((w, index) => {
      const lens = item(transform, index)
      if ('Translate' in w) use(variant(lens, 'Translate'), `${label} · Offset`, translateRanges(surface, space))
      else if ('Repeat' in w) use(variant(lens, 'Repeat'), `${label} · Repeat`, repeatRanges(surface, space))
      else {
        const name = `${label} · ${Object.keys(w)[0]}`
        transformProps(lens, surface, space).forEach((prop) => use(prop.lens, `${name} · ${prop.label}`, prop.ranges))
      }
    })
  }

  const shape = (lens: Lens<Shape>, label: string, transformLabel: string) => {
    transforms(orEmpty(field(lens, 'transform')), transformLabel, 'shape')
    const base = field(lens, 'base')
    const current = base.get()
    const sizes = shapeProps(base as Lens<ShapeNode>, surface)
    if (sizes.length > 0) {
      sizes.forEach((prop) => use(prop.lens, `${label} · ${prop.label}`, prop.ranges))
    } else if ('Bezier' in current) {
      const points = field(variant(base, 'Bezier'), 'points')
      points.get().forEach((_, i) => {
        use(field(item(points, i), 'point'), `${label} · Point ${i + 1}`, pointRanges(surface))
        use(field(item(points, i), 'handle'), `${label} · Point ${i + 1} · Handle`, pointRanges(surface))
      })
    } else if ('Polygon' in current || 'Polyline' in current) {
      // anything else has nothing here: a generator with no settings, or one the app doesn't have
      const points = 'Polygon' in current ? field(variant(base, 'Polygon'), 'points') : field(variant(base, 'Polyline'), 'points')
      points.get().forEach((_, i) => use(item(points, i), `${label} · Point ${i + 1}`, pointRanges(surface)))
    }
    const strokes = orEmpty(field(lens, 'adjust'))
    strokes.get().forEach((adjust, i) => {
      if ('Feather' in adjust) return use(field(variant(item(strokes, i), 'Feather'), 'width'), `${label} · Feather`, both(featherRange(surface)))
      if ('Shadow' in adjust) return shadowProps(item(strokes, i), surface).forEach((prop) => use(prop.lens, `${label} · Shadow · ${prop.label}`, prop.ranges))
      strokeProps(item(strokes, i), surface).forEach((prop) => use(prop.lens, `${label} · Stroke · ${prop.label}`, prop.ranges))
      fill(field(variant(item(strokes, i), 'Stroke'), 'fill'), `${label} · Stroke`)
    })
  }

  const stops = (lens: Lens<Stop[]>, label: string) =>
    lens.get().forEach((_, stop) => {
      use(field(item(lens, stop), 'color'), `${label} · Stop ${stop + 1}`, both(UNIT))
      use(field(item(lens, stop), 'at'), `${label} · Stop ${stop + 1} position`, both(UNIT))
    })

  const fill =(lens: Lens<Layer['fill']>, label: string) => {
    transforms(orEmpty(field(lens, 'transform')), `${label} · Fill`, 'fill')
    const base = field(lens, 'base')
    const current = base.get()
    if ('Solid' in current) {
      use(variant(base, 'Solid'), `${label} · Color`, both(UNIT))
    } else if ('Gradient' in current) {
      stops(field(variant(base, 'Gradient'), 'stops'), label)
    } else if ('Noise' in current) {
      const noise = variant(base, 'Noise')
      use(field(noise, 'scale'), `${label} · Scale`, both(NOISE_SCALE))
      use(field(noise, 'evolution'), `${label} · Evolution`, both(EVOLUTION))
      stops(field(noise, 'stops'), label)
    } else if ('Cells' in current) {
      const cells = variant(base, 'Cells')
      use(field(cells, 'scale'), `${label} · Scale`, both(NOISE_SCALE))
      use(field(cells, 'jitter'), `${label} · Jitter`, both(CELL_JITTER))
      use(field(cells, 'evolution'), `${label} · Evolution`, both(EVOLUTION))
      stops(field(cells, 'stops'), label)
    } else if ('Image' in current && current.Image.frame) {
      const frames = contentImageInfo(current.Image.name)?.frames
      use(field(variant(base, 'Image'), 'frame'), `${label} · Frame`, frameRanges(frames))
    } else if ('Spritesheet' in current && current.Spritesheet.sprite) {
      const { rows, columns } = current.Spritesheet
      use(field(variant(base, 'Spritesheet'), 'sprite'), `${label} · Sprite`, frameRanges(rows * columns))
    } else if ('External' in current) {
      imageGeneratorProps(base, surface).forEach((prop) => use(prop.lens, `${label} · ${prop.label}`, prop.ranges))
    } else if ('Scene' in current && current.Scene.start) {
      use(field(variant(base, 'Scene'), 'start'), `${label} · Start`, both(SCENE_START))
    }
    const adjust = orEmpty(field(lens, 'adjust'))
    adjust.get().forEach((current, i) => {
      const { label: name, range } = ADJUSTS[adjustKind(current)]
      use(adjustAmount(item(adjust, i)), `${label} · ${name}`, both(range))
    })
  }

  const graph = (lens: Lens<GraphMask>, label: string) => {
    const traversals = field(lens, 'traversals')
    traversals.get().forEach(({ name, from }, i) => {
      const traversal = item(traversals, i)
      const named = `${label} · ${name}`
      const speed = field(traversal, 'speed')
      if ('Rate' in speed.get()) use(variant(speed as Lens<Extract<Speed, { Rate: unknown }>>, 'Rate'), `${named} · Rate`, both(RATE))
      if ('Nearest' in from) use(variant(field(traversal, 'from'), 'Nearest'), `${named} · From`, translateRanges(surface, 'shape'))
      const algorithm = field(traversal, 'algorithm')
      const current = algorithm.get()
      if (typeof current !== 'string') {
        const [kind, settings] = Object.entries(current)[0]
        const wandering = algorithm as unknown as Lens<Record<string, { wander: Prop<number> }>>
        if ('wander' in settings) use(field(variant(wandering, kind), 'wander'), `${named} · Wander`, both(WANDER))
        if ('FanOut' in current) {
          const fan = variant(algorithm as Lens<Extract<TraversalAlgorithm, { FanOut: unknown }>>, 'FanOut')
          use(field(fan, 'angle'), `${named} · Arc angle`, both(FAN_ANGLE))
          use(field(fan, 'count'), `${named} · Additional paths`, both(FAN_COUNT))
        }
        if ('Growth' in current) {
          const growth = variant(algorithm as Lens<Extract<TraversalAlgorithm, { Growth: unknown }>>, 'Growth')
          use(field(growth, 'reach'), `${named} · Reach`, both(reachRange(surface)))
          use(field(growth, 'density'), `${named} · Density`, both(GROWTH_DENSITY))
          use(field(growth, 'branching'), `${named} · Branching`, both(BRANCHING))
        }
      }
      const target = traversalTarget(algorithm)
      const to = target?.get()
      if (target && to && 'Nearest' in to) use(variant(target, 'Nearest'), `${named} · To`, translateRanges(surface, 'shape'))
    })
  }

  const layers = field(scene, 'layers')
  layers.get().forEach(({ region, graph: layerGraph }, index) => {
    layerIndex = index
    surface = surfaces(layers.get()[index])
    const layer = item(layers, index)
    const label = layerLabel(layers.get()[index], index)

    use(layerVisible(layer), `${label} · Visible`, both(UNIT))
    fill(field(layer, 'fill'), label)
    if (region) shape(field(layer, 'region') as Lens<Shape>, label, `${label} · Region`)
    if (layerGraph) graph(field(layer, 'graph') as Lens<GraphMask>, `${label} · Graph`)
  })

  layerIndex = null
  surface = null

  const sounds = field(scene, 'sounds')
  sounds.get().forEach((sound, index) => use(soundVolume(item(sounds, index)), `${soundLabel(sound, index)} · Volume`, both(VOLUME)))

  const values = field(scene, 'values') as Lens<Record<string, NamedValue>>
  for (const [name, value] of Object.entries(values.get() ?? {})) {
    const kind = Object.keys(value)[0] as NamedValueKind
    if (kind === 'Int' || kind === 'Text') continue
    use(variant(field(values, name), kind), `Value · ${name}`, both(UNREFERENCED))
  }
  return uses
}

/** Whether a layer is drawn, which it always is when the file leaves it out, as the file does then */
export function layerVisible(layer: Lens<SceneLayer>): Lens<Prop<boolean>> {
  const visible = field(layer, 'visible')
  return { get: () => visible.get() ?? { Fixed: true }, set: (next) => visible.set('Fixed' in next && next.Fixed === true ? undefined : next) }
}

/** A sound layer's volume, read when it starts, which is a fixed 1 when the file leaves it out, as the file does then */
export function soundVolume(layer: Lens<SoundLayer>): Lens<Prop<number>> {
  const volume = field(layer, 'volume')
  return { get: () => volume.get() ?? { Fixed: 1 }, set: (next) => volume.set('Fixed' in next && next.Fixed === 1 ? undefined : next) }
}

/** What to call a layer, which is its place from the bottom until it's given a name */
export const layerLabel = (layer: SceneLayer, index: number) => layer.name ?? `Layer ${index + 1}`

const reading = (scene: Scene): Lens<Scene> => ({ get: () => scene, set: () => {} })

/** The names of the variables a scene's props read */
function referencedVariables(scene: Scene) {
  const names = new Set<string>()
  for (const { lens } of propUses(reading(scene))) {
    const prop = lens.get()
    if ('Variable' in prop) names.add(prop.Variable)
  }
  // text isn't a prop, so it's found on its own
  const visit = (value: unknown) => {
    if (Array.isArray(value)) return value.forEach(visit)
    if (value === null || typeof value !== 'object') return
    const text = (value as { Text?: { text?: TextSource } }).Text?.text
    if (text !== undefined && typeof text === 'object' && 'Variable' in text) names.add(text.Variable)
    Object.values(value).forEach(visit)
  }
  visit(scene.layers)
  return names
}

/** A prop on the timeline. `layer` is `null` for a sound layer's. */
export type SceneTrack = { prop: PropLens; layer: number | null; label: string; ranges: Ranges }

/** A traversal on the timeline: its layer, and its place among the layer's traversals */
export type SceneTraversal = { traversal: Lens<Traversal>; layer: number; index: number; label: string }

/** Every traversal in a scene, as each plays out along the timeline */
export function sceneTraversals(scene: Lens<Scene>): SceneTraversal[] {
  const layers = field(scene, 'layers')
  return layers.get().flatMap((layer, layerIndex) => {
    if (!layer.graph) return []
    const traversals = field(field(item(layers, layerIndex), 'graph') as Lens<GraphMask>, 'traversals')
    const label = `${layerLabel(layer, layerIndex)} · Graph`
    return layer.graph.traversals.map(({ name }, index) => ({ traversal: item(traversals, index), layer: layerIndex, index, label: `${label} · ${name}` }))
  })
}

/**
 * Seconds a traversal takes from its start: its time to finish in, or for one with a rate, `measured` by the machine
 * from the graph. `null` with nothing measured, as for one that visits nothing.
 */
export function traversalLength(traversal: Traversal, scene: Scene, measured: number | null): number | null {
  const { speed, start } = traversal
  if ('Rate' in speed) return measured
  return speed.Duration ?? Math.max((scene.timing?.duration ?? 0) - start, 0)
}

/** Every prop in a scene that changes along the timeline */
export function sceneTracks(scene: Lens<Scene>, surfaces?: LayerSurfaces): SceneTrack[] {
  return propUses(scene, surfaces).flatMap(({ lens, layer, label, ranges }) => {
    const prop = lens.get()
    return 'Keyframes' in prop || 'Random' in prop || 'Modulated' in prop ? [{ prop: lens, layer, label, ranges }] : []
  })
}

/**
 * Whether a track is set to stay put. That's only for the editing and isn't part of the scene: it's on the track so that
 * it goes where the track goes, the machine pays it no attention, and a scene read back from RON doesn't have it.
 */
export const isHidden = (prop: Prop<SceneValue>) => (Object.values(prop)[0] as { hidden?: boolean }).hidden === true

/** `prop`, a track, shown or hidden */
export function withHidden(prop: Prop<SceneValue>, hidden: boolean) {
  const [[kind, track]] = Object.entries(prop)
  return { [kind]: { ...track, hidden: hidden || undefined } } as Prop<SceneValue>
}

/** A spread that can only pick the point `height` of the way through it, from its low end at 0 to its high end at 1 */
function pointOf(spread: Spread, height: number): Spread {
  const point = ([low, high]: [number, number]): [number, number] => [low + (high - low) * height, low + (high - low) * height]
  if ('Pool' in spread) {
    const value = poolAt(spread.Pool, height)
    return { Pool: value ? [value] : [] }
  }
  if ('Float' in spread) return { Float: point(spread.Float) }
  if ('Vec2' in spread) return { Vec2: { x: point(spread.Vec2.x), y: point(spread.Vec2.y) } }
  return { Color: { hue: point(spread.Color.hue) } }
}

/**
 * A track that stays on its first value. Only the machine knows what a random prop's first pick comes to, so that stays
 * on the middle of its spread, as it does for anything else that needs a value for it here. A wave becomes a random
 * prop that can only pick where the wave starts, as its modulator may be moving other props too.
 */
function held(prop: Prop<SceneValue>, scene: Scene): Prop<SceneValue> {
  if ('Modulated' in prop) {
    const { modulator: name, spread, phase } = prop.Modulated
    const modulator = scene.modulators?.[name]
    if (!modulator) return prop
    const height = waveformHeight(modulator.waveform, wavePosition(modulator, startingValue(phase, scene, 0), 0, 0))
    return { Random: { picks: [newPick(0)], spread: pointOf(spread, height), seed: 0 } }
  }
  if ('Random' in prop) return { Random: { ...prop.Random, spread: pointOf(prop.Random.spread, 0.5) } }
  if ('ExternalEnvelope' in prop) return { Random: { picks: [newPick(0)], spread: pointOf(prop.ExternalEnvelope.spread, 0), seed: 0 } }
  return 'Keyframes' in prop && prop.Keyframes.keys.length > 0 ? { Fixed: prop.Keyframes.keys[0].value } : prop
}

/**
 * A layer as the editor works on it, with what it's drawn on alongside what it draws: lights, with `lights`, `surface`, and
 * `z`, or a display, named by `display`.
 */
export type SceneLayer = Layer & Partial<Omit<LightLayer, 'layer'>> & { display?: string }

/**
 * A scene as the editor works on it, with everything about a layer in one place. Its sound layers are apart from the
 * drawn ones in `layers`, as nothing about them is drawn, and go after them in the file.
 */
export type Scene = Omit<SceneFile, 'layers'> & { layers: SceneLayer[]; sounds: SoundLayer[] }

export function editedScene({ layers, ...scene }: SceneFile): Scene {
  const edited = layers.flatMap((on): SceneLayer[] => {
    if ('Sound' in on) return []
    if ('Display' in on) {
      const { layer, ...place } = on.Display
      return [{ ...layer, ...place }]
    }
    const { layer, ...place } = on.Lights
    return [{ ...layer, ...place }]
  })
  const sounds = layers.flatMap((on) => ('Sound' in on ? [on.Sound] : []))
  return { ...scene, layers: edited, sounds }
}

function sceneFile({ layers, sounds, ...scene }: Scene): SceneFile {
  const placed = layers.map(({ lights, z, surface, display, behind, ...layer }): SceneFileLayer =>
    display !== undefined ? { Display: { display, z, behind, layer } } : { Lights: { lights, z, surface: surface ?? 'Sequence', behind, layer } },
  )
  return { ...scene, layers: [...placed, ...sounds.map((sound): SceneFileLayer => ({ Sound: sound }))] }
}

/** What to call a sound layer: its name, or the file it plays without the folder and extension */
export const soundLabel = (layer: SoundLayer, index: number) =>
  layer.name ?? (layer.sound.split('/').at(-1)!.replace(/\.[^.]+$/, '') || `Sound ${index + 1}`)

/** The props in a scene following sound layer `name` with an envelope, named values included */
function envelopeUsers(scene: Lens<Scene>, name: string) {
  return propUses(scene).filter(({ lens }) => {
    const prop = lens.get()
    if (!('ExternalEnvelope' in prop)) return false
    const { source } = prop.ExternalEnvelope
    return 'Sound' in source && source.Sound.layer === name
  })
}

/**
 * A scene whose sound layer at `index` has a name, for an envelope to follow it by, and that name. A layer with a name
 * keeps it, and one without is named what it's called, unlike any other sound layer's name.
 */
export function withSoundNamed(scene: Scene, index: number): [Scene, string] {
  const sound = scene.sounds[index]
  if (sound.name !== undefined) return [scene, sound.name]
  const name = freshName(soundLabel(sound, index), (taken) => scene.sounds.some((other) => other.name === taken))
  return [{ ...scene, sounds: scene.sounds.map((other, at) => (at === index ? { ...other, name } : other)) }, name]
}

/**
 * A scene with its sound layer at `index` renamed `to`, or left unnamed for `undefined`, and the envelopes following it
 * following. Envelopes keep following the old name when it's taken away or `to` is another sound layer's name, as there's
 * then no saying which they mean.
 */
export function withSoundRenamed(scene: Scene, index: number, to: string | undefined): Scene {
  const from = scene.sounds[index].name
  let renamed: Scene = { ...scene, sounds: scene.sounds.map((sound, at) => (at === index ? { ...sound, name: to } : sound)) }
  if (from === undefined || to === undefined || from === to || scene.sounds.some((sound) => sound.name === to)) return renamed
  const editing: Lens<Scene> = { get: () => renamed, set: (next) => (renamed = next) }
  for (const { lens } of envelopeUsers(editing, from)) {
    const prop = lens.get() as Extract<Prop<SceneValue>, { ExternalEnvelope: unknown }>
    const { source } = prop.ExternalEnvelope
    if ('Sound' in source) lens.set({ ExternalEnvelope: { ...prop.ExternalEnvelope, source: { Sound: { ...source.Sound, layer: to } } } })
  }
  return renamed
}

/** Where on the timeline a sound layer's sound would end if it weren't cut off, if `length` says how long the sound is */
export const soundNaturalEnd = (layer: SoundLayer, length: number | null | undefined) => (length == null ? undefined : layer.start + length - (layer.skip ?? 0))

/** Where a sound layer plays to: where it's cut off, or else the end of its sound, if `length` says how long that is */
export const soundEnd = (layer: SoundLayer, length: number | null | undefined) => layer.end ?? soundNaturalEnd(layer, length)

/** `scene` with each of its sound layers changed by `edit` */
function withSounds(scene: Scene, edit: (layer: SoundLayer) => SoundLayer): Scene {
  return { ...scene, sounds: scene.sounds.map(edit) }
}

/** How to ask the machine for a scene: as it stands, or if any of its tracks are hidden, as it looks without them moving */
export function sceneSource(scene: Scene): SceneSource {
  let shown = scene
  const tracks = sceneTracks({ get: () => shown, set: (edited) => (shown = edited) })
  for (const { prop } of tracks) {
    if (isHidden(prop.get())) prop.set(held(prop.get(), scene))
  }
  const definition = sceneFile(scene)
  return shown === scene ? { Definition: definition } : { Preview: { scene: definition, shown: sceneFile(shown) } }
}

/** When a prop changes, in order: its keyframes, or the moments a value is picked */
export function trackTimes(prop: Prop<SceneValue>) {
  if ('Keyframes' in prop) return prop.Keyframes.keys.map((key) => key.at)
  return 'Random' in prop ? prop.Random.picks.map((pick) => pick.at) : []
}

/** `scene` with new times for what's on its timeline: the keyframes and picks of a prop */
function withTimes(scene: Scene, moments: <T extends { at: number }>(list: T[]) => T[]): Scene {
  let next = scene
  const tracks = sceneTracks({ get: () => next, set: (edited) => (next = edited) })
  for (const { prop } of tracks) {
    const current = prop.get()
    if ('Keyframes' in current) {
      prop.set({ Keyframes: { ...current.Keyframes, keys: moments(current.Keyframes.keys) } })
    } else if ('Random' in current) {
      prop.set({ Random: { ...current.Random, picks: moments(current.Random.picks) } })
    }
  }
  return next
}

/** `scene` with each traversal changed by `edit` */
function withTraversals(scene: Scene, edit: (traversal: Traversal) => Traversal): Scene {
  let next = scene
  for (const { traversal } of sceneTraversals({ get: () => next, set: (edited) => (next = edited) })) traversal.set(edit(traversal.get()))
  return next
}

/** `moments` with the last of them at `length` if any are past it, and those it comes up against kept a step apart */
function pulledBack<T extends { at: number }>(moments: T[], length: number): T[] {
  if (moments.every(({ at }) => at <= length)) return moments
  const pulled = [...moments]
  let latest = length
  for (let index = pulled.length - 1; index >= 0; index--) {
    latest = Math.max(Math.min(pulled[index].at, latest), 0)
    pulled[index] = { ...pulled[index], at: latest }
    latest -= TIME_STEP
  }
  return pulled
}

/** `scene` with a timeline `duration` long, as if it were typed in as the length */
export function withDuration(scene: Scene, duration: number): Scene {
  const timed = withTiming(scene, duration)
  return withTimesInLength({ ...timed, timing: { ...timed.timing!, duration } })
}

/** `scene` with what's past the end of its timeline brought back to the end */
export function withTimesInLength(scene: Scene): Scene {
  const length = scene.timing?.duration
  if (length === undefined) return scene
  const timed = withTimes(scene, (moments) => pulledBack(moments, length))
  // one that runs past the end is left to show that it does
  const traversed = withTraversals(timed, (traversal) => (traversal.start < length ? traversal : { ...traversal, start: Math.max(length - TIME_STEP, 0) }))
  // a sound has to start before the end, as one at the end is the start of the next cycle
  return withSounds(traversed, (layer) => ({ ...layer, start: Math.min(layer.start, Math.max(length - TIME_STEP, 0)) }))
}

/** `scene` with its length and everything on its timeline scaled by `by`. What's past the end stays past a longer one. */
export function withTimesScaled(scene: Scene, by: number): Scene {
  const timed = withTimes(scene, (moments) => moments.map((moment) => ({ ...moment, at: moment.at * by })))
  // a rate is left as it is, as it's in steps and not seconds
  const scaled = withTraversals(timed, ({ start, speed, ...traversal }) => ({
    ...traversal,
    start: start * by,
    speed: 'Duration' in speed && speed.Duration !== null ? { Duration: speed.Duration * by } : speed,
  }))
  const soundsScaled = withSounds(scaled, ({ start, end, ...layer }) => ({ ...layer, start: start * by, ...(end !== undefined && { end: end * by }) }))
  const next = { ...soundsScaled, timing: soundsScaled.timing && { ...soundsScaled.timing, duration: soundsScaled.timing.duration * by } }
  return by < 1 ? withTimesInLength(next) : next
}

/**
 * `next` without its timing once `current`'s last track is gone, as the timing was only there for them and would
 * otherwise end a scene that's meant to stay up. A sound keeps it, as a sound is placed on the timeline and played
 * along it.
 */
export function withoutDroppedTiming(current: Scene, next: Scene): Scene {
  const tracks = (scene: Scene) => sceneTracks(reading(scene)).length
  if (!next.timing || tracks(current) === 0 || tracks(next) > 0 || traverses(next) || next.sounds.length > 0) return next
  const { timing, ...rest } = next
  droppedTiming = timing
  return rest
}

/** Whether a scene has traversals or responds to them, which plays out over time as keyframes do */
function traverses(scene: Scene) {
  return scene.layers.some((layer) => traversalNames(layer).length > 0) || propUses(reading(scene)).some(({ lens }) => 'Visit' in lens.get())
}

function lerp(a: SceneValue, b: SceneValue, by: number): SceneValue {
  // true or false holds until the key it arrives at, as on the machine
  if (typeof a === 'boolean') return by >= 1 ? b : a
  if (typeof a === 'number') return a + ((b as number) - a) * by
  const mixed = a.map((channel, i) => (lerp(channel, (b as number[])[i], by) as number))
  return (a.length === 4 ? mixed.map(Math.round) : mixed) as SceneValue
}

/**
 * `track` with a key added at a time, so that the scene looks as it did. Between two keys that's the value partway
 * from one to the next as if by a straight line, which is close enough for a curve to start from.
 */
export function withKey(track: Keyframes<SceneValue>, at: number): Keyframes<SceneValue> {
  const { keys } = track
  const after = keys.findIndex((key) => key.at > at)
  const index = after === -1 ? keys.length : after
  const [before, next] = [keys[index - 1], keys[index]]
  const value = !before ? next.value : !next ? before.value : lerp(before.value, next.value, (at - before.at) / (next.at - before.at))
  // the stretch up to the new key is still the one `next` was curving
  const curve: Curve = next?.curve ?? 'Linear'
  return { ...track, keys: [...keys.slice(0, index), { at, value, curve }, ...keys.slice(index)] }
}

/**
 * Moves the moment at `index` to a time, passing any others on the way as the format has them in order, and says where
 * it's ended up. A time another is already at is skipped over, as two dots there couldn't be told apart.
 */
export function moveMoment<T extends { at: number }>(moments: Lens<T[]>, index: number, at: number) {
  const list = moments.get()
  const others = removed(list, index)
  if (others.some((other) => Math.abs(other.at - at) < TIME_STEP / 2)) return index
  const place = others.filter((other) => other.at < at).length
  moments.set([...others.slice(0, place), { ...list[index], at }, ...others.slice(place)])
  return place
}

/** `keys` with a copy of the one at `index` at another time */
export function withKeyCopy(keys: Key<SceneValue>[], index: number, at: number): Key<SceneValue>[] {
  return [...keys, { ...keys[index], at }].sort((a, b) => a.at - b.at)
}

/**
 * A response to `traversal` where a number rests at 0 and goes to the top of its range on each visit, taking a step to
 * get there, a step there, and a step back. A position or a color rests at `current`, and goes nowhere until it's given
 * somewhere to go.
 */
export function newVisit(traversal: string, current: SceneValue, [range]: Ranges): VisitResponse<SceneValue> {
  const [from, to] = typeof current === 'number' ? [0, range.max] : typeof current === 'boolean' ? [false, true] : [current, current]
  return { traversal, from, to, smooth_in: 1, hold: 1, smooth_out: 1, curve_in: 'Linear', curve_out: 'Linear', overlap: 'Max' }
}

/**
 * `layer` with every visit response and fit that refers to a traversal by `from` referring to it by `to` instead, for
 * when a traversal is renamed
 */
export function withTraversalRenamed(layer: SceneLayer, from: string, to: string): SceneLayer {
  const renamed = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(renamed)
    if (value === null || typeof value !== 'object') return value
    const entries = Object.entries(value).map(([key, inner]) => {
      if (key === 'Fit' && inner === from) return [key, to]
      if (key === 'Visit' && (inner as VisitResponse<SceneValue>).traversal === from) return [key, { ...(inner as object), traversal: to }]
      return [key, renamed(inner)]
    })
    return Object.fromEntries(entries)
  }
  const { graph, ...rest } = layer
  const traversals = graph?.traversals.map((traversal) => (traversal.name === from ? { ...traversal, name: to } : traversal))
  return { ...(renamed(rest) as SceneLayer), ...(graph && { graph: { ...graph, traversals: traversals! } }) }
}

/** The traversals something in `layer` responds to or fits to */
export function usedTraversals(layer: SceneLayer): Set<string> {
  const used = new Set<string>()
  const visit = (value: unknown) => {
    if (Array.isArray(value)) return value.forEach(visit)
    if (value === null || typeof value !== 'object') return
    for (const [key, inner] of Object.entries(value)) {
      if (key === 'Fit' && typeof inner === 'string') used.add(inner)
      if (key === 'Visit') used.add((inner as VisitResponse<SceneValue>).traversal)
      visit(inner)
    }
  }
  const { graph: _, ...rest } = layer
  visit(rest)
  return used
}

/** A moment to pick a value, held until the next one */
export function newPick(at: number): Pick {
  return { at, smooth_in: 0, smooth_out: 0 }
}

/** `random` with one more moment to pick a value */
export function withPick(random: Random, at: number): Random {
  return { ...random, picks: [...random.picks, newPick(at)].sort((a, b) => a.at - b.at) }
}

/**
 * `next` without the variables that `current` read and it doesn't, so a variable goes away with the last prop using
 * it. One that nothing has read yet stays, as whoever wrote it may be about to use it.
 */
export function withoutDroppedVariables(current: Scene, next: Scene): Scene {
  const stillRead = referencedVariables(next)
  const dropped = [...referencedVariables(current)].filter((name) => !stillRead.has(name))
  if (dropped.length === 0 || !next.variables) return next
  const variables = { ...next.variables }
  for (const name of dropped) delete variables[name]
  return { ...next, variables }
}

/** The ranges for a variable's sliders, from the first prop that reads it */
export function variableRanges(scene: Scene, name: string, surfaces: LayerSurfaces): Ranges {
  const use = propUses(reading(scene), surfaces).find(({ lens }) => {
    const prop = lens.get()
    return 'Variable' in prop && prop.Variable === name
  })
  return use?.ranges ?? both(UNREFERENCED)
}

/** The same range on both axes */
export const both = (range: Range): Ranges => [range, range]

export const UNIT: Range = { min: 0, max: 1, step: 0.01, rest: 0 }
/** A sound's volume: 1 is as recorded, and above it louder */
export const VOLUME: Range = { min: 0, max: 2, step: 0.01, rest: 1 }
export const ROTATION: Range = { min: -180, max: 180, step: 1, rest: 0 }
export const HUE: Range = { min: 0, max: 360, step: 1, rest: 0 }
const OPACITY: Range = { ...UNIT, rest: 1 }
/** A multiplier that can go either way, and leaves things alone at 1 */
const FACTOR: Range = { min: 0, max: 2, step: 0.01, rest: 1 }
export const UNREFERENCED: Range = { min: -100, max: 100, step: 0.1, rest: 0 }
const FILL_MOVE: Range = { min: -1, max: 1, step: 0.01, rest: 0 }
const SCALE: Range = { min: 0, max: 16, step: 0.01, rest: 1 }
/** A noise fill's largest blobs, as a share of its region's shorter side */
/** How far cells' points stray from a grid */
export const CELL_JITTER: Range = { min: 0, max: 1, step: 0.01, rest: 1 }
export const NOISE_SCALE: Range = { min: 0.02, max: 2, step: 0.01, rest: 0.25 }
/** A noise fill's evolution, which loops at every whole number */
export const EVOLUTION: Range = { min: 0, max: 4, step: 0.01, spreadEnd: 1, rest: 0 }
/** Steps a second, or for a traversal that goes by distance, scene units a second */
export const RATE: Range = { min: 0.1, max: 60, step: 0.1, rest: 10 }
/** How much longer a traversal's edges can be made at random, as a fraction of each */
export const WANDER: Range = { min: 0, max: 5, step: 0.01, rest: 0 }
/** Degrees a fan out's arc spans */
export const FAN_ANGLE: Range = { min: 0, max: 360, step: 1, rest: 80 }
/** How many nodes a fan out goes to besides its target */
export const FAN_COUNT: Range = { min: 0, max: 16, step: 1, rest: 3 }
/** How many offshoots a growth sends out from its path */
export const GROWTH_DENSITY: Range = { min: 0, max: 32, step: 1, rest: 4 }
/** The chance a growth's offshoot sends out one of its own */
export const BRANCHING: Range = { ...UNIT, rest: 0.3 }
/** Steps of a visit response's timing */
export const STEPS: Range = { min: 0, max: 10, step: 0.1, rest: 0 }
/** An envelope's attack or release, in seconds: fine enough for a few milliseconds */
export const SLEW: Range = { min: 0, max: 2, step: 0.005, rest: 0 }
/** Decibels an envelope is turned up or down by before its gate */
export const GAIN: Range = { min: -24, max: 24, step: 0.5, rest: 0 }
/** Waves per scene cycle, at least one, as `MIN_RATE` in frontbox-gfx has it. Fractions carry a wave on across cycles. */
export const WAVE_RATE: Range = { min: 1, max: 16, step: 0.25, rest: 1 }
/** Beats of the music per wave, for a modulator synced to them: from a sixteenth note up to four bars of four */
export const WAVE_BEATS: Range = { min: 0.25, max: 16, step: 0.25, rest: 1 }
/** A fraction of a star's leg is dropped, so a spread goes one past the last, as it does for `frameRanges` */
/** A number written out as text, such as a bonus counted up */
export const NUMBER: Range = { min: 0, max: 100_000, step: 1, rest: 0 }
export const LEGS: Range = { min: 1, max: 32, step: 1, spreadEnd: 33, rest: 5 }
/** How many copies a revolve makes, which also drops a fraction */
export const COPIES: Range = { min: 1, max: 32, step: 1, spreadEnd: 33, rest: 4 }
/** Degrees a revolve spreads its copies over */
export const REVOLVE_ANGLE: Range = { min: -360, max: 360, step: 1, rest: 360 }
/** How far a bulge curves a shape's straight sides out, or in below 0, as a fraction of their length */
export const BULGE: Range = { min: -1, max: 1, step: 0.01, rest: 0 }
/** How far a shift moves a shape's middle, as a share of the way to one end or the other */
export const SHIFT: Range = { min: -1, max: 1, step: 0.01, rest: 0 }
/** How far a warp pushes, as a share of the region's shorter side */
export const WARP_AMOUNT: Range = { min: 0, max: 0.5, step: 0.01, rest: 0.05 }
/** Seconds into the scene a scene fill draws when the scene it's in starts */
export const SCENE_START: Range = { min: 0, max: 60, step: 0.1, rest: 0 }
/** Degrees a prism turns its face, from the far side one way round to the other */
export const PRISM_TURN: Range = { min: -180, max: 180, step: 1, rest: 0 }
/** How many faces a prism has, 2 for a flat card */
export const PRISM_FACES: Range = { min: 2, max: 12, step: 1, rest: 4 }
/** How far a chevron's point rises, and how far up its notch reaches, as a share of its height */
export const NOTCH: Range = { ...UNIT, rest: 0.5 }
/** How wide a star's legs are where they meet, as a fraction of its radius. It rests at 2·tan(18°), where a 5-legged
 * star's sides line up into a pentagram. */
export const LEG_WIDTH: Range = { min: 0, max: 2, step: 0.01, rest: 0.65 }
/** How many times a spiral goes around, as `MAX_TURNS` in frontbox-gfx caps it */
export const TURNS: Range = { min: 0, max: 64, step: 0.05, rest: 3 }
/** How much farther apart each of a spiral's turns is than the one inside it, from even at 0 */
export const FLARE: Range = { min: 0, max: 3, step: 0.01, rest: 0 }
/** How many times a wave crosses its box, which drops a fraction as a star's legs do */
export const RUNS: Range = { min: 1, max: 64, step: 1, spreadEnd: 65, rest: 6 }

export type AdjustKind = KeysOf<ColorAdjust>

/** What to call each kind of adjust, what to call its amount, and its range, which rests where it changes nothing */
export const ADJUSTS: Record<AdjustKind, { label: string; amount: string; variableName: string; range: Range }> = {
  HueShift: { label: 'Hue shift', amount: 'Degrees', variableName: 'hue_shift', range: HUE },
  Opacity: { label: 'Opacity', amount: 'Opacity', variableName: 'opacity', range: OPACITY },
  Brightness: { label: 'Brightness', amount: 'Brightness', variableName: 'brightness', range: FACTOR },
  Contrast: { label: 'Contrast', amount: 'Contrast', variableName: 'contrast', range: FACTOR },
}

export const adjustKind = (adjust: ColorAdjust) => Object.keys(adjust)[0] as AdjustKind

/** The amount of an adjust of any kind */
export function adjustAmount(lens: Lens<ColorAdjust>): Lens<Prop<number>> {
  return {
    get: () => Object.values(lens.get())[0],
    set: (value) => lens.set({ [adjustKind(lens.get())]: value } as ColorAdjust),
  }
}

/** An adjust that changes nothing, until it's changed */
export function newAdjust(kind: AdjustKind) {
  return { [kind]: { Fixed: ADJUSTS[kind].range.rest } } as ColorAdjust
}

/**
 * Any of an animated image's frames, or a good many until it's known how many there are. A fraction of a frame is
 * dropped, so a spread goes one past the last, which gives the last the same odds as any other.
 */
export function frameRanges(frames = 100): Ranges {
  return both({ min: 0, max: Math.max(frames - 1, 1), step: 1, spreadEnd: Math.max(frames, 2), rest: 0 })
}

export function translateRanges(surface: Surface, space: TransformSpace): Ranges {
  if (space === 'fill') return both(FILL_MOVE)
  if (!surface) return [UNIT, { min: -0.5, max: 0.5, step: 0.01, rest: 0 }]
  // half its size past each edge, so a shape can be moved on from off to one side and off again past the other
  const along = (size: number) => ({ ...span(-size / 2, size * 1.5), rest: 0 })
  return [along(surface[0]), along(surface[1])]
}

/** How far apart a repeat's copies are on each axis: up to the whole of what it's on, and 0 for an axis it leaves alone */
export function repeatRanges(surface: Surface, space: TransformSpace): Ranges {
  if (space === 'fill' || !surface) return both({ min: 0, max: 1, step: 0.01, rest: 0 })
  return [
    { ...span(0, surface[0]), rest: 0 },
    { ...span(0, surface[1]), rest: 0 },
  ]
}

export function scaleRanges(): Ranges {
  return both(SCALE)
}

/** A transform that copies or cuts a shape, which has a center */
export type CopyKind = 'Mirror' | 'Revolve' | 'Bisect'
export const COPY_KINDS: CopyKind[] = ['Mirror', 'Revolve', 'Bisect']

/** A transform that reshapes a shape's outline */
export type ReshapeKind = 'Shift' | 'Bulge' | 'Round'
export const RESHAPE_KINDS: ReshapeKind[] = ['Shift', 'Bulge', 'Round']

/** A prop of a shape or a transform, with what to call it, its value if it has nothing to take one from, and its ranges */
export type PropField = { key: string; label: string; fallback: SceneValue; lens: Lens<Prop<SceneValue>>; ranges: Ranges }

/**
 * The props of a transform that has props of its own rather than being one. For a rotate, how far it turns, then the
 * point it turns around, from the center. For a scale, how much, then the point that stays put, from the center. For a mirror, revolve, or bisect, its center, which is in the space the transforms before
 * it put the shape in, then how its line is turned or how its copies are spread. For a shift, how far it moves the
 * shape's middle, then how its line is turned. For a warp, how far it pushes, how big its ripples are, and its
 * evolution. None for other transforms.
 */
export function transformProps(transform: Lens<Transform>, surface: Surface, space: TransformSpace): PropField[] {
  const current = transform.get()
  if ('Rotate' in current) {
    const rotate = variant(transform as Lens<Extract<Transform, { Rotate: unknown }>>, 'Rotate')
    const anchor = space === 'fill' ? both(FILL_MOVE) : pointRanges(surface)
    return [propField('degrees', 'Rotation', 0, both(ROTATION), field(rotate, 'degrees')), propField('anchor', 'Anchor', [0, 0], anchor, field(rotate, 'anchor'))]
  }
  if ('Scale' in current) {
    const scale = variant(transform as Lens<Extract<Transform, { Scale: unknown }>>, 'Scale')
    const anchor = space === 'fill' ? both(FILL_MOVE) : pointRanges(surface)
    return [propField('amount', 'Amount', 1, scaleRanges(), field(scale, 'amount')), propField('anchor', 'Anchor', [0, 0], anchor, field(scale, 'anchor'))]
  }
  if ('Shift' in current) {
    const shift = variant(transform as Lens<Extract<Transform, { Shift: unknown }>>, 'Shift')
    return [
      propField('amount', 'Amount', SHIFT.rest!, both(SHIFT), field(shift, 'amount')),
      propField('rotation', 'Rotation', 0, both(ROTATION), field(shift, 'rotation')),
    ]
  }
  if ('Warp' in current) {
    const warp = variant(transform as Lens<Extract<Transform, { Warp: unknown }>>, 'Warp')
    return [
      propField('amount', 'Amount', WARP_AMOUNT.rest!, both(WARP_AMOUNT), field(warp, 'amount')),
      propField('scale', 'Scale', NOISE_SCALE.rest!, both(NOISE_SCALE), field(warp, 'scale')),
      propField('evolution', 'Evolution', 0, both(EVOLUTION), field(warp, 'evolution')),
    ]
  }
  if ('Prism' in current) {
    const prism = variant(transform as Lens<Extract<Transform, { Prism: unknown }>>, 'Prism')
    return [
      propField('turn', 'Turn', PRISM_TURN.rest!, both(PRISM_TURN), field(prism, 'turn')),
      propField('faces', 'Faces', PRISM_FACES.rest!, both(PRISM_FACES), field(prism, 'faces')),
    ]
  }
  const center = (lens: Lens<unknown>) => propField('center', 'Center', [0, 0], pointRanges(surface), lens)
  if ('Revolve' in current) {
    const revolve = variant(transform as Lens<Extract<Transform, { Revolve: unknown }>>, 'Revolve')
    return [
      center(field(revolve, 'center')),
      propField('angle', 'Angle', REVOLVE_ANGLE.rest!, both(REVOLVE_ANGLE), field(revolve, 'angle')),
      propField('count', 'Count', COPIES.rest!, both(COPIES), field(revolve, 'count')),
    ]
  }
  if (!('Mirror' in current) && !('Bisect' in current)) return []
  // a mirror and a bisect both have a line through their center
  const line = variant(transform as Lens<Record<'Mirror' | 'Bisect', Extract<Transform, { Mirror: unknown }>['Mirror']>>, 'Mirror' in current ? 'Mirror' : 'Bisect')
  return [center(field(line, 'center')), propField('rotation', 'Rotation', 0, both(ROTATION), field(line, 'rotation'))]
}

/** A stroke's width. Its fill's props are listed with the fill. */
export function strokeProps(adjust: Lens<ShapeAdjust>, surface: Surface): PropField[] {
  const stroke = variant(adjust, 'Stroke')
  return [propField('width', 'Width', 0, both(strokeRange(surface)), field(stroke, 'width'))]
}

/** A shadow's offset, how soft it is, how far it grows past the shape, and its color */
export function shadowProps(adjust: Lens<ShapeAdjust>, surface: Surface): PropField[] {
  const shadow = variant(adjust, 'Shadow')
  return [
    propField('offset', 'Offset', [0, 0], shadowOffsetRanges(surface), field(shadow, 'offset')),
    propField('blur', 'Blur', 0, both(featherRange(surface)), field(shadow, 'blur')),
    propField('spread', 'Spread', 0, both(roundRange(surface)), field(shadow, 'spread')),
    propField('color', 'Color', [255, 255, 255, 255], both(UNIT), field(shadow, 'color')),
  ]
}

/**
 * A white glow: no offset, as soft as a new feather, and grown by half that, so it's at its brightest at the shape's
 * edge and fades out past it
 */
export function newShadow(surface: Surface): ShapeAdjust {
  const blur = featherRange(surface).rest!
  return { Shadow: { offset: { Fixed: [0, 0] }, blur: { Fixed: blur }, spread: { Fixed: blur / 2 }, color: { Fixed: [255, 255, 255, 255] } } }
}

/** A feather a fifth the size of a new shape */
export function newFeather(surface: Surface): ShapeAdjust {
  return { Feather: { width: { Fixed: featherRange(surface).rest! } } }
}

/** Whether a fill draws nothing: a solid that's fully transparent, which the editor shows as no fill */
export function isNoFill(fill: SceneLayer['fill']): boolean {
  const base = fill.base
  return 'Solid' in base && 'Fixed' in base.Solid && base.Solid.Fixed[3] === 0
}

/** A white stroke a tenth the size of a new shape, along its edge */
export function newStroke(surface: Surface): ShapeAdjust {
  return { Stroke: { width: { Fixed: strokeRange(surface).rest! }, fill: { base: { Solid: { Fixed: [255, 255, 255, 255] } } } } }
}

/**
 * The sizes of a shape that isn't made of points, and the props that say how it's drawn. None for one that is. Text's
 * width and height are its box, and its size is its font's em.
 */
export function shapeProps(base: Lens<ShapeNode>, surface: Surface): PropField[] {
  const current = base.get()
  const [across, down] = sizeRanges(surface)
  const round = both(roundRange(surface))
  const size = (key: string, label: string, ranges: Ranges, lens: Lens<unknown>) => propField(key, label, 0, ranges, lens)
  const shaped = (key: string, label: string, range: Range, lens: Lens<unknown>) => propField(key, label, range.rest!, both(range), lens)
  if ('Circle' in current) return [size('radius', 'Radius', round, field(variant(base, 'Circle'), 'radius'))]
  if ('Ellipse' in current) {
    const ellipse = variant(base, 'Ellipse')
    return [size('rx', 'RX', both(radius(across)), field(ellipse, 'rx')), size('ry', 'RY', both(radius(down)), field(ellipse, 'ry'))]
  }
  if ('Rect' in current) {
    const rect = variant(base, 'Rect')
    return [size('width', 'Width', both(across), field(rect, 'width')), size('height', 'Height', both(down), field(rect, 'height'))]
  }
  if ('Diamond' in current) {
    const diamond = variant(base, 'Diamond')
    return [
      size('width', 'Width', both(across), field(diamond, 'width')),
      size('height', 'Height', both(down), field(diamond, 'height')),
    ]
  }
  if ('Star' in current) {
    const star = variant(base, 'Star')
    return [
      size('radius', 'Radius', round, field(star, 'radius')),
      shaped('legs', 'Legs', LEGS, field(star, 'legs')),
      shaped('leg_width', 'Leg width', LEG_WIDTH, field(star, 'leg_width')),
    ]
  }
  if ('Chevron' in current) {
    const chevron = variant(base, 'Chevron')
    return [
      size('width', 'Width', both(across), field(chevron, 'width')),
      size('height', 'Height', both(down), field(chevron, 'height')),
      shaped('notch', 'Notch', NOTCH, field(chevron, 'notch')),
    ]
  }
  if ('Spiral' in current) {
    const spiral = variant(base, 'Spiral')
    return [
      size('radius', 'Radius', round, field(spiral, 'radius')),
      shaped('turns', 'Turns', TURNS, field(spiral, 'turns')),
      shaped('flare', 'Flare', FLARE, field(spiral, 'flare')),
    ]
  }
  if ('Wave' in current) {
    const wave = variant(base, 'Wave')
    return [
      size('width', 'Width', both(across), field(wave, 'width')),
      size('height', 'Height', both(down), field(wave, 'height')),
      shaped('runs', 'Runs', RUNS, field(wave, 'runs')),
    ]
  }
  if ('Text' in current) {
    const text = variant(base, 'Text')
    const props = [
      size('width', 'Width', both(across), field(text, 'width')),
      size('height', 'Height', both(down), field(text, 'height')),
      size('size', 'Size', both(textSizeRange(current.Text.font, surface)), field(text, 'size')),
      size('kerning', 'Kerning', both(textSpacingRange(current.Text, surface)), field(text, 'kerning')),
      size('leading', 'Leading', both(textSpacingRange(current.Text, surface)), field(text, 'leading')),
    ]
    const source = field(text, 'text')
    if ('Number' in current.Text.text) props.push(propField('value', 'Number', 0, both(NUMBER), field(variant(source, 'Number'), 'value')))
    return props
  }
  if ('External' in current) {
    // one for each setting its generator has, whether or not the scene sets it
    return (shapeGenerator(current.External.generator)?.settings ?? []).map((setting) =>
      propField(setting.name, settingLabel(setting.name), setting.default, both(settingRange(setting, surface)), generatorSetting(base, setting)),
    )
  }
  return []
}

/** One for each setting an external fill's image generator has, whether or not the scene sets it. None for any other fill, or a generator the app doesn't have. */
export function imageGeneratorProps(base: Lens<FillNode>, surface: Surface): PropField[] {
  const current = base.get()
  if (!('External' in current)) return []
  return (imageGenerator(current.External.generator)?.settings ?? []).map((setting) =>
    propField(setting.name, settingLabel(setting.name), setting.default, both(settingRange(setting, surface)), generatorSetting(base, setting)),
  )
}

/** One of the settings of an external shape's or fill's generator, which is at its default while the scene leaves it out */
export function generatorSetting(base: Lens<ShapeNode> | Lens<FillNode>, setting: GeneratorSettingInfo): Lens<Prop<number>> {
  // both name their generator and set its settings the same way
  const settings = field(variant(base as Lens<ShapeNode>, 'External'), 'settings')
  const rest: Prop<number> = { Fixed: setting.default }
  return {
    get: () => settings.get()?.[setting.name] ?? rest,
    set: (value) => settings.set({ ...settings.get(), [setting.name]: value }),
  }
}

/** A generator setting's name as a label: `target_x` is "Target x" */
export function settingLabel(name: string) {
  const words = name.replaceAll('_', ' ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}

/**
 * How far a generator's setting can be moved: its own range, or for one without, as far each way as what it's on is
 * across, as a setting is often a place or a size
 */
function settingRange(setting: GeneratorSettingInfo, surface: Surface): Range {
  const [width, height] = surface ?? [1, 0]
  const reach = Math.max(width, height, Math.abs(setting.default) * 2)
  const [min, max] = setting.range ?? [-reach, reach]
  const span = max - min
  return { min, max, step: span <= 2 ? 0.01 : span <= 50 ? 0.1 : 1, rest: setting.default }
}

function propField(key: string, label: string, fallback: SceneValue, ranges: Ranges, lens: Lens<unknown>): PropField {
  return { key, label, fallback, ranges, lens: lens as Lens<Prop<SceneValue>> }
}

/** How wide and tall a new shape is: half of what it's on, and a sequence runs from 0 to 1 */
export function newShapeSize(surface: Surface) {
  const [width, height] = surface ?? [1, 0]
  return (height > 0 ? Math.min(width, height) : width) / 2
}

/** A shape's width and height, which can go up to the size of what it's on */
export function sizeRanges(surface: Surface): Ranges {
  const rest = newShapeSize(surface)
  if (!surface) return both({ ...UNIT, rest })
  return [{ ...span(0, surface[0]), rest }, { ...span(0, surface[1]), rest }]
}

/** An ellipse's radius along an axis of `sizeRanges`, which comes to the same size of shape */
export function radius(size: Range): Range {
  return { ...size, rest: size.rest! / 2 }
}

/** A size of a shape that's the same every way around, which can use the wider of `sizeRanges` */
export function roundRange(surface: Surface): Range {
  const [across, down] = sizeRanges(surface)
  return radius(across.max > down.max ? across : down)
}

/** How far a growth's offshoots can end from its path, which can be as far as `roundRange` goes */
export function reachRange(surface: Surface): Range {
  const range = roundRange(surface)
  return { ...range, rest: Math.round(newShapeSize(surface) / 4 / range.step) * range.step }
}

/**
 * Text's size, which can be as big as `roundRange` goes. A pixel font's goes in whole multiples of its pixel size, so it
 * stays crisp.
 */
export function textSizeRange(font: string, surface: Surface): Range {
  const range = roundRange(surface)
  const pixels = fontPixelSize(font)
  if (!pixels) return range
  return { min: pixels, max: pixels * Math.max(Math.floor(range.max / pixels), 1), step: pixels, rest: pixels }
}

/**
 * Room added between text's characters or lines, either way up to a quarter of what `roundRange` goes to. A pixel font
 * at a fixed size goes in whole font pixels, as the renderer rounds it to them.
 */
export function textSpacingRange(text: { font: string; size: Prop<number> }, surface: Surface): Range {
  const reach = roundRange(surface).max / 4
  const range = { ...span(-reach, reach), rest: 0 }
  const pixels = fontPixelSize(text.font)
  return pixels && 'Fixed' in text.size ? { ...range, step: text.size.Fixed / pixels } : range
}

/** The nearest size a pixel font is crisp at, which is `size` for a font that isn't one */
export function crispTextSize(font: string, size: number): number {
  const pixels = fontPixelSize(font)
  return pixels ? Math.max(Math.round(size / pixels), 1) * pixels : size
}

/** The radius a round gives a shape's corners, which can be as big as `roundRange` goes */
export function cornerRange(surface: Surface): Range {
  return { ...roundRange(surface), rest: 0 }
}

/** How wide a stroke is, which can be as wide as `roundRange` goes */
export function strokeRange(surface: Surface): Range {
  const range = roundRange(surface)
  return { ...range, rest: Math.max(Math.round(newShapeSize(surface) / 10 / range.step), 1) * range.step }
}

/** How wide a feather softens a shape's edge, as far as `roundRange` goes */
export function featherRange(surface: Surface): Range {
  const range = roundRange(surface)
  return { ...range, rest: Math.max(Math.round(newShapeSize(surface) / 5 / range.step), 1) * range.step }
}

/** How far a shadow can be moved from its shape, either way, as far as `roundRange` goes */
export function shadowOffsetRanges(surface: Surface): Ranges {
  const range = roundRange(surface)
  return both({ ...range, min: -range.max, rest: 0 })
}

/** A polygon's points, in the shape's own space around its center */
export function pointRanges(surface: Surface): Ranges {
  if (!surface) return both({ min: -1, max: 1, step: 0.01 })
  return [span(-surface[0], surface[0]), span(-surface[1], surface[1])]
}

/** A range with a round step of about a 200th of its width */
function span(min: number, max: number): Range {
  const rough = (max - min) / 200
  const magnitude = 10 ** Math.floor(Math.log10(rough))
  const step = [1, 2, 5, 10].map((n) => n * magnitude).find((candidate) => candidate >= rough) ?? rough
  return { min, max, step }
}
