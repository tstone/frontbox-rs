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

/** A music track's settings, which have nothing in them for one without any. Throws what to show if they can't be read. */
export async function readTrack(name: string): Promise<Track> {
  const response = await fetch(trackUrl(name))
  if (!response.ok) throw new Error((await response.text()) || "The track's settings couldn't be read")
  return response.json()
}

/** Writes a music track's settings. Throws what to show if they can't be saved. */
export async function saveTrack(name: string, track: Track): Promise<void> {
  const headers = { 'Content-Type': 'application/json' }
  const response = await fetch(trackUrl(name), { method: 'PUT', headers, body: JSON.stringify(track) })
  if (!response.ok) throw new Error((await response.text()) || "The track's settings couldn't be saved")
}
