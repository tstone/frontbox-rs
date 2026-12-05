import { createSignal } from 'solid-js'
import type { ResourceListing } from '../types/generated/ResourceListing'
import type { Analysis } from '../types/generated/Analysis'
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

/** Each analysis a track's analysis file holds, in the order the file numbers them, as `Analysis::ALL` has them */
const ANALYSES: Analysis[] = ['Rms', 'Bass', 'Mid', 'High']

/**
 * A music track analyzed on the machine: each analysis's curve, from 0 to 1 at its loudest, `rate` values a second from
 * the start of the track. `current` is whether it's of the track as it is now, rather than one it's since been replaced by.
 * `tempo` is the track's tempo and first beat as detected, which can be wrong, most often by half or twice the tempo;
 * `sureness` is how well that fits, from 0 to 1.
 */
export type TrackAnalysis = {
  rate: number
  curves: Partial<Record<Analysis, Float32Array>>
  tempo: { bpm: number; first_beat: number; sureness: number } | null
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
  if (version !== 1 && version !== 2) throw new Error(`The track's analysis is version ${version}, which this console doesn't read`)
  // after the track's length and hash, which tell the machine whether it's current
  const rate = view.getFloat32(22, true)
  const length = view.getUint32(26, true)
  const count = view.getUint8(30)
  const curves: TrackAnalysis['curves'] = {}
  let at = 31
  let tempo: TrackAnalysis['tempo'] = null
  // version 1 had no tempo
  if (version >= 2) {
    const detected = view.getUint8(at) === 1
    const [bpm, first_beat, sureness] = [0, 1, 2].map((index) => view.getFloat32(at + 1 + index * 4, true))
    if (detected) tempo = { bpm, first_beat, sureness }
    at += 13
  }
  for (let index = 0; index < count; index++) {
    const analysis = ANALYSES[view.getUint8(at)]
    at += 1
    const values = new Float32Array(length)
    for (let value = 0; value < length; value++) values[value] = view.getUint16(at + value * 2, true) / 65535
    at += length * 2
    if (analysis) curves[analysis] = values
  }
  return { rate, curves, tempo }
}
