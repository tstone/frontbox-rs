import { createEffect, createResource, createSignal, onCleanup, type Accessor } from 'solid-js'
import { musicUrl, readTrack } from '../../state/resources'
import type { Track } from '../../types/generated/Track'
import type { Playback } from './playback'

export type PreviewTrack = ReturnType<typeof createPreviewTrack>

/** How far the track can drift from the preview's clock before it's put back in step, in seconds */
const MOST_DRIFT = 0.08

/** How often the track is checked against the preview's clock, in milliseconds */
const DRIFT_CHECK_MS = 500

/**
 * A music track played under the preview of a scene that keeps time with the music, to see it against what it's for. It
 * starts from the track's first beat as the scene does, and goes on across the scene's cycles. It plays in the browser,
 * in step with the preview's clock, while the scene `keepsTime` with the music. It's the editor's alone, kept for each
 * scene by its name, and never written into the scene, which doesn't know what will be playing over it on the machine.
 */
export function createPreviewTrack(scene: Accessor<string>, playback: Playback, keepsTime: Accessor<boolean>) {
  const [name, setNameState] = createSignal<string | null>(readPreviewTracks()[scene()] ?? null)
  const [details] = createResource(name, async (name): Promise<Track> => {
    try {
      return (await readTrack(name)).track
    } catch {
      // a track that's gone plays nothing, and gives no tempo
      return {}
    }
  })
  const audio = new Audio()
  audio.preload = 'auto'

  createEffect(() => {
    const chosen = name()
    audio.pause()
    if (chosen) audio.src = musicUrl(chosen)
    else audio.removeAttribute('src')
  })

  /** Where in the track the preview is: as far past its first beat as the preview is past the scene's start */
  const expected = () => (details()?.first_beat ?? 0) + playback.elapsed()

  createEffect(() => {
    if (!name() || !keepsTime() || !playback.moving()) {
      audio.pause()
      return
    }
    audio.currentTime = expected()
    // a browser can refuse to play until the page has been interacted with, which pressing play has done
    audio.play().catch(() => {})
    const check = setInterval(() => {
      if (Math.abs(audio.currentTime - expected()) > MOST_DRIFT) audio.currentTime = expected()
    }, DRIFT_CHECK_MS)
    onCleanup(() => clearInterval(check))
  })

  onCleanup(() => {
    audio.pause()
    audio.removeAttribute('src')
  })

  return {
    /** The track chosen, by its name as music */
    name,
    /** The tempo in the chosen track's file, once it's been read. `undefined` without one. */
    bpm: () => details()?.bpm ?? undefined,
    /** Chooses a track to play under the preview, or none. Gives back its tempo, for the scene to take. */
    choose: async (next: string | null): Promise<number | undefined> => {
      setNameState(next)
      writePreviewTrack(scene(), next)
      if (!next) return undefined
      try {
        return (await readTrack(next)).track.bpm ?? undefined
      } catch {
        return undefined
      }
    },
  }
}

/** The track each scene's preview plays, by the scene's name */
const PREVIEW_TRACKS_KEY = 'frontbox-console.scene-preview-tracks'

function readPreviewTracks(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(PREVIEW_TRACKS_KEY) ?? '{}')
  } catch {
    return {}
  }
}

function writePreviewTrack(scene: string, track: string | null) {
  try {
    const { [scene]: _, ...others } = readPreviewTracks()
    localStorage.setItem(PREVIEW_TRACKS_KEY, JSON.stringify(track ? { ...others, [scene]: track } : others))
  } catch {
    // storage can be unavailable (private windows); the track still plays for this session
  }
}
