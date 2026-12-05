import { createSignal } from 'solid-js'
import type { ResourceListing } from '../types/generated/ResourceListing'
import type { Track } from '../types/generated/Track'

const EMPTY: ResourceListing = { scenes: [], images: [], fonts: [], sounds: [], music: [], palettes: [], shape_generators: [], image_generators: [] }

const [listing, setListing] = createSignal<ResourceListing>(EMPTY)
const [listFailed, setListFailed] = createSignal(false)

/** Everything in the app's resources that the Resources tab lists, by kind, as of the last scan */
export const resources = listing
export const resourcesFailed = listFailed

/** Scans the content folder, which can change on the machine at any time */
export async function refreshResources() {
  try {
    const response = await fetch('/content/resources')
    if (!response.ok) throw new Error(response.statusText)
    setListing(await response.json())
    setListFailed(false)
  } catch {
    setListFailed(true)
  }
}

/** A path for a URL, each part of a name encoded on its own so its slashes stay */
const encodePath = (name: string) => name.split('/').map(encodeURIComponent).join('/')

/** Where a music track's audio is served */
export const musicUrl = (name: string) => `/content/music/${encodePath(name)}`

/** Where a sound's audio is served */
export const soundUrl = (name: string) => `/content/sounds/${encodePath(name)}`

const trackUrl = (name: string) => `/content/tracks/${encodePath(name)}`

/**
 * Deletes a file from the content folder: an image, font, sound, music track (with its settings), or palette, by its
 * kind in the listing. Throws what to show if it can't.
 */
export async function deleteResourceFile(kind: 'images' | 'fonts' | 'sounds' | 'music' | 'palettes', name: string): Promise<void> {
  const response = await fetch(`/content/files/${kind}/${encodePath(name)}`, { method: 'DELETE' })
  if (!response.ok) throw new Error((await response.text()) || "The file couldn't be deleted")
}

/**
 * A music track's settings, which have nothing in them for one without any. A settings file that's there but can't be
 * read gives none, with `unreadable` saying why, so they can be set again and saved over it. Throws what to show for a
 * track that isn't there.
 */
export async function readTrack(name: string): Promise<{ track: Track; unreadable?: string }> {
  const response = await fetch(trackUrl(name))
  if (response.status === 404) throw new Error('There is no such track')
  if (!response.ok) return { track: {}, unreadable: (await response.text()) || "The track's settings couldn't be read" }
  return { track: await response.json() }
}

/** Writes a music track's settings. Throws what to show if they can't be saved. */
export async function saveTrack(name: string, track: Track): Promise<void> {
  const headers = { 'Content-Type': 'application/json' }
  const response = await fetch(trackUrl(name), { method: 'PUT', headers, body: JSON.stringify(track) })
  if (!response.ok) throw new Error((await response.text()) || "The track's settings couldn't be saved")
}

const analysisUrl = (name: string) => `/content/analysis/${encodePath(name)}`

/**
 * A music track analyzed on the machine, `rate` values a second from the start of the track: its loudness, from 0 to 1
 * at its loudest, and the loudness of each of its octaves (`OCTAVES` in `lib/bands`), on a scale they share, which any
 * band of it comes from (`bandCurve`). `current` is whether it's of the track as it is now, rather than one it's since
 * been replaced by. `tempo` is the track's tempo and first beat as detected, which can be wrong, most often by half or
 * twice the tempo; `confidence` is how well that fits, from 0 to 1.
 */
export type TrackAnalysis = {
  rate: number
  loudness: Float32Array
  octaves: Float32Array[]
  tempo: { bpm: number; first_beat: number; confidence: number } | null
  current: boolean
}

/** A music track's analysis, or `null` for one that hasn't been analyzed. Throws what to show if it can't be read. */
export async function readAnalysis(name: string): Promise<TrackAnalysis | null> {
  const response = await fetch(analysisUrl(name))
  if (response.status === 404) return null
  if (!response.ok) throw new Error((await response.text()) || "The track's analysis couldn't be read")
  return { ...parseAnalysis(await response.arrayBuffer()), current: response.headers.get('x-analysis-current') === 'true' }
}

/** Has the machine analyze a music track and write it beside the track, which takes a while for a long one. Throws what to show if it can't. */
export async function analyzeTrack(name: string): Promise<void> {
  const response = await fetch(analysisUrl(name), { method: 'POST' })
  if (!response.ok) throw new Error((await response.text()) || "The track couldn't be analyzed")
}

/** An analysis file's contents, as `SoundAnalysis::to_bytes` in frontbox-gfx writes them */
function parseAnalysis(buffer: ArrayBuffer): Omit<TrackAnalysis, 'current'> {
  const view = new DataView(buffer)
  if (String.fromCharCode(...new Uint8Array(buffer, 0, 4)) !== 'FBSA') throw new Error("The track's analysis file isn't one")
  const version = view.getUint16(4, true)
  if (version !== 3) throw new Error(`The track's analysis is version ${version}, which this console doesn't read, so it needs analyzing again`)
  // after the track's length and hash, which tell the machine whether it's current
  const rate = view.getFloat32(22, true)
  const length = view.getUint32(26, true)
  const detected = view.getUint8(30) === 1
  const [bpm, first_beat, confidence] = [0, 1, 2].map((index) => view.getFloat32(31 + index * 4, true))
  const tempo = detected ? { bpm, first_beat, confidence } : null
  let at = 43
  const loudness = new Float32Array(length)
  for (let value = 0; value < length; value++) loudness[value] = view.getUint16(at + value * 2, true) / 65535
  at += length * 2
  const count = view.getUint8(at)
  at += 1
  const octaves: Float32Array[] = []
  for (let octave = 0; octave < count; octave++) {
    // after its middle, which is always that of `OCTAVES` in turn
    at += 4
    const values = new Float32Array(length)
    for (let value = 0; value < length; value++) values[value] = fromDecibels(view.getUint16(at + value * 2, true))
    at += length * 2
    octaves.push(values)
  }
  return { rate, loudness, octaves, tempo }
}

/** How far below the loudest an octave is kept, in decibels, as `DECIBEL_FLOOR` in frontbox-gfx has it */
const DECIBEL_FLOOR = 96

/** An octave's value as a file keeps it, from 0 to 1 */
function fromDecibels(kept: number): number {
  if (kept === 0) return 0
  return 10 ** ((((kept - 1) / 65534) * DECIBEL_FLOOR - DECIBEL_FLOOR) / 20)
}

/** Adds a sound or music track to the content folder as `name`. Throws what to show if it can't, such as the name being taken. */
export async function addResourceFile(kind: 'sounds' | 'music', name: string, file: Blob): Promise<void> {
  const response = await fetch(`/content/files/${kind}/${encodePath(name)}`, { method: 'PUT', body: file })
  if (!response.ok) throw new Error((await response.text()) || `${name} couldn't be added`)
}

/**
 * Moves a file in the content folder to `to`, into another folder or renamed where it is, making any folder it needs.
 * A track takes its settings and analysis with it. Throws what to show if it can't, such as the name being taken.
 */
export async function moveResourceFile(kind: 'scenes' | 'images' | 'fonts' | 'sounds' | 'music', from: string, to: string): Promise<void> {
  const headers = { 'Content-Type': 'application/json' }
  const response = await fetch('/content/moves', { method: 'POST', headers, body: JSON.stringify({ kind, from, to }) })
  if (!response.ok) throw new Error((await response.text()) || `${from} couldn't be moved`)
}
