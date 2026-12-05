import { createSignal, untrack } from 'solid-js'
import type { ClipCanvas } from '../types/generated/ClipCanvas'
import type { ClipSound } from '../types/generated/ClipSound'
import type { PreviewTrack } from '../types/generated/PreviewTrack'
import type { ReferenceScene } from '../types/generated/ReferenceScene'
import type { RenderedClip } from '../types/generated/RenderedClip'
import type { RenderedScene } from '../types/generated/RenderedScene'
import type { SceneSize } from '../types/generated/SceneSize'
import type { SceneSource } from '../types/generated/SceneSource'
import { sendToMachine } from './console'

type SceneRenderReply = { rendered: RenderedScene } | { error: string }

export type SceneRender = SceneRenderReply & {
  /** What was asked for */
  source: SceneSource
  /** Whether this answers the latest request, rather than one a newer edit has replaced */
  settled: boolean
}

/** How long to wait for a reply before asking again. A reply can be lost to a reconnect. */
const REPLY_TIMEOUT_MS = 1000

/** The same for a clip, which has a whole cycle to render */
const CLIP_TIMEOUT_MS = 30000

/** What's drawn, another scene from the content folder drawn with it, if any, and the music played under it, if any */
type Target = { source: SceneSource; size: SceneSize; reference: ReferenceScene | null; music: PreviewTrack | null }

const newSeed = () => Math.floor(Math.random() * 2 ** 32)

/**
 * What the preview's random choices come from. It stays the same while a play of the scene is under way, so its moments
 * agree, and a new play gets a new one, as each playback on the machine does.
 */
let seed = newSeed()

/** What the preview's random choices come from now, for showing the same ones elsewhere */
export const scenePreviewSeed = () => seed

/** Starts a new play of the scene, with random choices of its own. Clips of the last one are let go. */
export function reseedScenePreview() {
  seed = newSeed()
  clipsRendered = null
  setClips(new Map())
}

/** A cycle of a scene, rendered ahead so it can be played without asking the machine for each frame */
export type SceneClip = {
  frames: number
  /** The strip and the displays, as a render has them */
  canvases: ClipCanvasFrames[]
  /** Where each light's colors are in a frame */
  lightIndex: Map<string, number>
  /** Each frame's lights, as red, green, and blue */
  lights: Uint8Array
  /** The clips the cycle starts, in the order they start */
  sounds: ClipSound[]
}

/** One of a clip's canvases, with each frame's points as a canvas takes them */
export type ClipCanvasFrames = ClipCanvas & { points: Uint8ClampedArray<ArrayBuffer> }

const [render, setRender] = createSignal<SceneRender | null>(null)

/** The machine's last reply; `null` until the first one */
export const sceneRender = render

let inFlight: { timeout: ReturnType<typeof setTimeout> } | null = null
let waiting: (Target & { time: number; cycle: number | null; seed: number }) | null = null
// what the next reply answers, which outlives `inFlight` as a slow render is still worth having. `null` once forgotten.
let asked: SceneSource | null = null

/**
 * Asks the machine to render a scene. One request runs at a time and only the newest waits, so dragging a slider can't
 * queue up renders. Waits a tick so that the edits of one change go together.
 */
export function renderScene(source: SceneSource, size: SceneSize, time: number, cycle: number | null, reference: ReferenceScene | null, music: PreviewTrack | null = null) {
  waiting = { source, size, time, cycle, reference, music, seed }
  queueMicrotask(sendWaiting)
}

function sendWaiting() {
  if (inFlight || !waiting) return
  const { source, size, time, cycle, reference, music, seed } = waiting
  waiting = null
  sendToMachine({ type: 'RenderScene', source, size, time, cycle, reference, seed, music })
  asked = source
  inFlight = { timeout: setTimeout(replied, REPLY_TIMEOUT_MS) }
}

function replied() {
  if (inFlight) clearTimeout(inFlight.timeout)
  inFlight = null
  sendWaiting()
}

/** Called by the console for the machine's reply */
export function receiveSceneRender(reply: SceneRenderReply) {
  if (asked) setRender({ ...reply, source: asked, settled: waiting === null })
  replied()
}

/** Lets go of everything to do with the scene that's been rendering, including replies still on their way */
export function forgetSceneRender() {
  asked = null
  waiting = null
  setRender(null)
  clipInFlight = null
  clipsWanted = null
  clipsRendered = null
  setClips(new Map())
  setClipRendering(false)
  setClipError(null)
}

const [clips, setClips] = createSignal<ReadonlyMap<number, SceneClip>>(new Map())
const [clipRendering, setClipRendering] = createSignal(false)
const [clipError, setClipError] = createSignal<string | null>(null)

/** The clip of a cycle, if it's rendered. It may be of an earlier edit of the scene while `sceneClipRendering` is set. */
export const sceneClip = (cycle: number) => clips().get(cycle) ?? null
/** Whether the first of the cycles asked for is still to come, as the ones after it are only rendered ahead */
export const sceneClipRendering = clipRendering
export const sceneClipError = clipError

let nextClipId = 0
/** A clip is of a scene as drawn with a seed, as another seed draws it differently */
type ClipTarget = Target & { seed: number }

let clipInFlight: { id: number; target: ClipTarget; cycle: number; timeout: ReturnType<typeof setTimeout> } | null = null
let clipsWanted: (ClipTarget & { cycles: number[] }) | null = null
// what `clips` are of
let clipsRendered: ClipTarget | null = null

const sameTarget = (a: ClipTarget, b: ClipTarget | null) =>
  b !== null &&
  a.seed === b.seed &&
  a.source === b.source &&
  a.size.lights === b.size.lights &&
  a.size.width === b.size.width &&
  a.size.height === b.size.height &&
  a.reference?.name === b.reference?.name &&
  a.music?.track === b.music?.track &&
  a.music?.from === b.music?.from

/**
 * Has the machine render these cycles of a scene, in order, and lets go of any others. Runs as `renderScene` does, one
 * at a time with only the newest scene waiting, and does nothing for a clip that's already rendered.
 */
export function renderClips(source: SceneSource, size: SceneSize, reference: ReferenceScene | null, cycles: number[], music: PreviewTrack | null = null) {
  clipsWanted = { source, size, reference, music, seed, cycles }
  // called from effects, which shouldn't run again for what this does to the clips
  untrack(() => {
    const kept = [...clips()].filter(([cycle]) => cycles.includes(cycle))
    if (sameTarget(clipsWanted!, clipsRendered) && kept.length < clips().size) setClips(new Map(kept))
    sendMissingClip()
  })
}

function sendMissingClip() {
  const wanted = clipsWanted
  const rendered = wanted !== null && sameTarget(wanted, clipsRendered)
  const cycle = wanted?.cycles.find((cycle) => !rendered || !clips().has(cycle))
  setClipRendering(cycle !== undefined && cycle === wanted?.cycles[0])
  if (clipInFlight || !wanted || cycle === undefined) return

  const { source, size, reference, music, seed } = wanted
  const target = { source, size, reference, music, seed }
  const id = nextClipId++
  sendToMachine({ type: 'RenderClip', id, ...target, cycle })
  clipInFlight = { id, target, cycle, timeout: setTimeout(() => clipReplied(id), CLIP_TIMEOUT_MS) }
}

function clipReplied(id: number) {
  if (clipInFlight?.id !== id) return
  clearTimeout(clipInFlight.timeout)
  clipInFlight = null
  sendMissingClip()
}

/** Called by the console for each clip: a binary message without its first byte */
export function receiveSceneClip(message: ArrayBuffer) {
  const headerLength = new DataView(message).getUint32(0, true)
  const header: RenderedClip = JSON.parse(new TextDecoder().decode(new Uint8Array(message, 4, headerLength)))
  if (clipInFlight?.id !== header.id) return
  const { target, cycle } = clipInFlight

  const { frames, lights, sounds } = header
  // each canvas's frames go together, one canvas after another
  let start = 4 + headerLength
  const canvases = header.canvases.map((canvas) => {
    const length = frames * canvas.width * canvas.height * 4
    const points = new Uint8ClampedArray(message, start, length)
    start += length
    return { ...canvas, points }
  })
  const clip = {
    frames,
    canvases,
    lightIndex: new Map(lights.map((name, index) => [name, index])),
    lights: new Uint8Array(message, start),
    sounds,
  }
  setClips((rendered) => new Map(sameTarget(target, clipsRendered) ? [...rendered, [cycle, clip]] : [[cycle, clip]]))
  clipsRendered = target
  setClipError(null)
  clipReplied(header.id)
}

export function receiveSceneClipFailed(id: number, error: string) {
  if (clipInFlight?.id !== id) return
  // not asked for again, as it would only fail again
  if (clipsWanted && sameTarget(clipsWanted, clipInFlight.target)) {
    clipsWanted = null
    setClipError(error)
  }
  clipReplied(id)
}
