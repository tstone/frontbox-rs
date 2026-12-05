import { createEffect, createMemo, createResource, createSignal, on, onCleanup, untrack, type Accessor } from 'solid-js'
import { musicUrl, readTrack } from '../../state/resources'
import type { PreviewTrack } from '../../types/generated/PreviewTrack'
import type { Track } from '../../types/generated/Track'
import type { Playback } from './playback'

export type PreviewTrackPlayer = ReturnType<typeof createPreviewTrack>

/** How far behind the preview the track can fall before it's put back where the preview is, in seconds */
const MOST_BEHIND = 0.25

/**
 * A music track played under the preview of a scene that keeps time with the music, to see it against what it's for. It
 * starts from the track's first beat as the scene does, and goes on across the scene's cycles. It plays in the browser,
 * as the preview's clock, while the scene `keepsTime` with the music. It's the editor's alone, kept for each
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

  const firstBeat = () => untrack(details)?.first_beat ?? 0

  // Started and stopped only as play is: not as the preview moves on to another cycle, or waits on frames to show. While
  // it plays, it's the preview's clock, so the two stay together without the track being moved under it.
  // it waits for the first frames to show, so the start of the scene isn't skipped, then plays on through any wait after
  let started = false
  const plays = createMemo(() => {
    if (!playback.playing() || name() === null || !keepsTime()) return (started = false)
    if (playback.moving()) started = true
    return started
  })
  createEffect(
    on([plays, details], ([plays]) => {
      if (!plays) {
        audio.pause()
        playback.follow(null)
        return
      }
      // as far past its first beat as the preview is past the scene's start
      audio.currentTime = firstBeat() + playback.elapsed()
      // a browser can refuse to play until the page has been interacted with, which pressing play has done
      audio.play().catch(() => {})
      playback.follow(() => {
        // once it has ended, or while it buffers, the preview goes on by itself
        if (audio.paused || audio.readyState < HTMLMediaElement.HAVE_FUTURE_DATA) return null
        const at = audio.currentTime - firstBeat()
        if (!Number.isFinite(at)) return null
        // behind the preview, as the scene's times were just moved to a new tempo, or a seek didn't take: it's put where
        // the preview is, rather than the preview waiting for it to get there. One ahead is caught up to.
        if (at < playback.elapsed() - MOST_BEHIND) {
          audio.currentTime = firstBeat() + playback.elapsed()
          return null
        }
        return at
      })
    }),
  )

  onCleanup(() => {
    audio.pause()
    audio.removeAttribute('src')
  })

  return {
    /** The track chosen, by its name as music */
    name,
    /**
     * The music the scene is rendered with, so what follows the music in it follows this track: from its first beat, as
     * it plays here. `null` without one, while the scene doesn't keep time with the music, or while it's being read.
     */
    music: (): PreviewTrack | null => {
      const track = name()
      if (track === null || !keepsTime() || details.loading) return null
      return { track, from: details()?.first_beat ?? 0 }
    },
    /** The tempo in the chosen track's file, once it's been read. `undefined` without one, and while another is being read. */
    bpm: () => (details.loading ? undefined : (details()?.bpm ?? undefined)),
    /**
     * Chooses a track to play under the preview, or none. Gives back its tempo, for the scene to take. It's only kept for
     * the scene once the scene is saved, along with the tempo it gave it.
     */
    choose: async (next: string | null): Promise<number | undefined> => {
      setNameState(next)
      if (!next) return undefined
      try {
        return (await readTrack(next)).track.bpm ?? undefined
      } catch {
        return undefined
      }
    },
    /** Keeps the chosen track for the scene, as the scene is saved */
    remember: () => writePreviewTrack(scene(), name()),
    /** Goes back to the track kept for the scene, as its changes are thrown away */
    restore: () => setNameState(readPreviewTracks()[scene()] ?? null),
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
