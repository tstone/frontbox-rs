import { Dialog } from '@ark-ui/solid/dialog'
import { createEffect, createMemo, createResource, createSignal, For, Match, on, onCleanup, onMount, Show, Switch, type JSX } from 'solid-js'
import { createStore, reconcile } from 'solid-js/store'
import { Portal } from 'solid-js/web'
import * as icons from '../../components/icons'
import { machine, sendToMachine } from '../../state/console'
import { contentImageInfo, contentImageUrl } from '../../state/contentImages'
import { addFontFromGallery, fontCredit, fontFamily, fontPreviewSize, refreshContentFonts } from '../../state/contentFonts'
import { readContentScene } from '../../state/contentScenes'
import { playContentSound } from '../../state/contentSounds'
import { imageGenerator, refreshImageGenerators } from '../../state/imageGenerators'
import { analyzeTrack, musicUrl, readAnalysis, readTrack, saveTrack, soundUrl } from '../../state/resources'
import { renderScene, sceneRender } from '../../state/sceneRender'
import { refreshShapeGenerators, shapeGenerator } from '../../state/shapeGenerators'
import type { GeneratorSettingInfo } from '../../types/generated/GeneratorSettingInfo'
import type { RenderedCanvas } from '../../types/generated/RenderedCanvas'
import type { Rgb } from '../../types/generated/Rgb'
import type { Scene } from '../../types/generated/Scene'
import type { Track } from '../../types/generated/Track'
import { deletable, type Item, type Kind } from './kinds'
import TrackWaveform from './TrackWaveform'
import { likelyBpm, round, roundBpm } from '../../lib/tempo'

/** Every letter, digit, and common mark, in lines short enough to fit the preview at its size */
const FONT_SAMPLE = ['ABCDEFGHIJKLM', 'NOPQRSTUVWXYZ', 'abcdefghijklm', 'nopqrstuvwxyz', '0123456789', '!?.,:;+-*/%()']

/** How tall a font's capitals are drawn in its preview, in CSS pixels */
const FONT_CAP_HEIGHT = 28

/** The most an image is scaled up to, to fill where it's shown */
const MAX_IMAGE_SCALE = 16

/** How wide an image is scaled up to fill in its card, in CSS pixels */
const PREVIEW_IMAGE_WIDTH = 520

/** Where the BitFontMaker2 gallery is, to find a font to add */
const FONT_GALLERY = 'https://www.pentacom.jp/pentacom/bitfontmaker2/gallery/'

/** What a scene's preview is drawn at: the scene editor's size until it's changed there */
const SCENE_SIZE = { lights: 32, width: 128, height: 32 }

/**
 * An item: a toolbar of what can be done with it, what it's called and where it's from, then what it is, in cards: a
 * scene's displays and what it's made of, an image, a font's letters, a sound, a track and its settings
 */
export default function ResourcePreview(props: {
  kind: Kind
  item: Item
  /** What can be made of the kind, at the start of the toolbar */
  create?: JSX.Element
  onEdit?: () => void
  onRename?: () => void
  onDelete: () => void
}) {
  const name = () => props.item.name
  const [enlarged, setEnlarged] = createSignal(false)
  const credit = () => (props.kind === 'fonts' ? fontCredit(name()) : undefined)
  onMount(() => {
    if (props.kind === 'fonts') refreshContentFonts()
  })

  const meta = () => {
    const lines: string[] = []
    if (props.item.generator) lines.push(props.item.generator === 'shape' ? 'A shape generator.' : 'An image generator.')
    if (name().includes('/')) lines.push(`In ${name().slice(0, name().lastIndexOf('/'))}`)
    if (props.item.built_in) lines.push('Comes with frontbox.')
    else if (props.item.from_code && props.kind !== 'generators') lines.push("Added by the app's code.")
    if (props.item.replaced) lines.push('A file at this path in the content folder is used in its place.')
    const known = credit()
    if (known) lines.push([known.author && `By ${known.author}`, known.license].filter(Boolean).join(', '))
    return lines
  }

  return (
    <>
      <div class="resource-toolbar">
        <div class="resource-toolbar-group">{props.create}</div>
        <div class="resource-toolbar-group">
          <Switch>
            <Match when={props.kind === 'images'}>
              <button type="button" class="resource-button" onClick={() => setEnlarged(true)}>
                <icons.Maximize2 aria-hidden="true" /> Show bigger
              </button>
            </Match>
            <Match when={props.kind === 'sounds'}>
              <button type="button" class="resource-button" onClick={() => playContentSound(name(), 1)}>
                <icons.Monitor aria-hidden="true" /> Play on the machine
              </button>
            </Match>
            <Match when={credit()}>
              {(known) => (
                <a class="resource-button" href={known().url} target="_blank" rel="noreferrer" title="Its page in the BitFontMaker2 gallery">
                  <icons.ExternalLink aria-hidden="true" /> Source
                </a>
              )}
            </Match>
          </Switch>
          <Show when={props.onRename && deletable(props.kind, props.item) && !props.item.replaced}>
            <button type="button" class="resource-button" onClick={() => props.onRename?.()}>
              <icons.PenLine aria-hidden="true" /> Rename or move
            </button>
          </Show>
          <Show when={deletable(props.kind, props.item)}>
            <button
              type="button"
              class="resource-button danger"
              title={props.item.replaced ? 'Delete the file, going back to the one that comes with it' : undefined}
              onClick={() => props.onDelete()}
            >
              <icons.Trash aria-hidden="true" /> Delete
            </button>
          </Show>
          <Show when={props.onEdit}>
            <button type="button" class="resource-button primary" onClick={() => props.onEdit?.()}>
              <icons.SquarePen aria-hidden="true" /> Edit
            </button>
          </Show>
        </div>
      </div>
      <header class="resource-header">
        <div class="resource-heading">
          <h2 title={name()}>{name().split('/').pop() ?? name()}</h2>
          <For each={meta()}>{(line) => <p class="resource-meta">{line}</p>}</For>
        </div>
      </header>
      <Switch>
        <Match when={props.kind === 'scenes'}>
          <SceneDetail name={name()} />
        </Match>
        <Match when={props.kind === 'images'}>
          <ImagePreview name={name()} enlarged={enlarged()} onEnlarge={setEnlarged} />
        </Match>
        <Match when={props.kind === 'fonts'}>
          <FontPreview name={name()} />
        </Match>
        <Match when={props.kind === 'sounds'}>
          <SoundPlayer src={soundUrl(name())} />
        </Match>
        <Match when={props.kind === 'music'}>
          <TrackEditor name={name()} />
        </Match>
        <Match when={props.item.generator === 'shape'}>
          <GeneratorPreview settings={shapeGenerator(name())?.settings} refresh={refreshShapeGenerators} />
        </Match>
        <Match when={props.item.generator === 'image'}>
          <GeneratorPreview settings={imageGenerator(name())?.settings} refresh={refreshImageGenerators} />
        </Match>
      </Switch>
    </>
  )
}

/**
 * A scene as the machine draws it at a moment, on each display it draws on and the lights it lights, with a slider for
 * the moment, and what it's made of: its timing, its layers, what it reads, and what it plays
 */
function SceneDetail(props: { name: string }) {
  const [source] = createResource(() => props.name, readContentScene)
  const [time, setTime] = createSignal<number | null>(null)
  // the scene as the machine read it, kept while the next moment is drawn
  const [scene, setScene] = createSignal<Scene | null>(null)
  const [canvases, setCanvases] = createSignal<RenderedCanvas[]>([])
  const [lights, setLights] = createSignal<[string, Rgb][]>([])
  const [failed, setFailed] = createSignal<string | null>(null)

  const duration = () => scene()?.timing?.duration ?? null
  // halfway through, as many scenes start empty and build up
  const moment = () => time() ?? (duration() ?? 0) / 2

  createEffect(() => {
    const ron = source()
    if (ron === undefined || machine.connection !== 'connected') return
    renderScene({ Ron: ron }, SCENE_SIZE, moment(), null, null)
  })

  // only the reply for this scene, as the editor asks for its own
  createEffect(() => {
    const reply = sceneRender()
    const ron = source()
    if (!reply || ron === undefined || !('Ron' in reply.source) || reply.source.Ron !== ron) return
    if ('error' in reply) {
      setFailed(reply.error)
      return
    }
    setFailed(null)
    setScene(reply.rendered.scene)
    setCanvases(reply.rendered.canvases.filter((canvas) => canvas.display !== null))
    setLights(Object.entries(reply.rendered.light_colors).filter(([, { r, g, b }]) => r + g + b > 0))
  })

  const facts = createMemo(() => sceneFacts(scene()))

  return (
    <>
      <Show when={source.error}>
        <p class="resource-error">{String(source.error)}</p>
      </Show>
      <Show when={failed()}>{(text) => <p class="resource-error">{text()}</p>}</Show>
      <section class="resource-card">
        <div class="resource-card-bar">
          <h3 class="pane-title">Preview</h3>
          <Show when={duration()}>
            {(seconds) => (
              <label class="resource-moment">
                <input type="range" min="0" max={seconds()} step="0.01" value={moment()} onInput={(e) => setTime(e.currentTarget.valueAsNumber)} aria-label="Moment" />
                <span class="mono">{moment().toFixed(2)} s</span>
              </label>
            )}
          </Show>
        </div>
        <Show when={machine.connection === 'connected'} fallback={<p class="resource-hint">The machine draws the preview, once it's connected.</p>}>
          <Show when={canvases().length > 0 || lights().length > 0} fallback={<p class="resource-hint">{scene() ? 'Nothing is drawn at this moment.' : 'Drawing…'}</p>}>
            <For each={canvases()}>
              {(canvas) => (
                <figure class="resource-scene-canvas">
                  <PixelCanvas canvas={canvas} />
                  <figcaption>{canvas.display}</figcaption>
                </figure>
              )}
            </For>
            <Show when={lights().length > 0}>
              <figure class="resource-scene-canvas">
                <div class="resource-lights">
                  <For each={lights()}>{([light, { r, g, b }]) => <span class="resource-light" style={{ background: `rgb(${r}, ${g}, ${b})` }} title={light} />}</For>
                </div>
                <figcaption>{lights().length === 1 ? '1 light lit' : `${lights().length} lights lit`}</figcaption>
              </figure>
            </Show>
          </Show>
        </Show>
      </section>
      <Show when={facts()}>
        {(known) => (
          <section class="resource-card">
            <h3 class="pane-title">What it's made of</h3>
            <dl class="resource-facts">
              <For each={known()}>
                {([term, value]) => (
                  <>
                    <dt>{term}</dt>
                    <dd>{value}</dd>
                  </>
                )}
              </For>
            </dl>
          </section>
        )}
      </Show>
    </>
  )
}

/** A scene's timing, layers, variables, and sounds, as terms and what they are */
function sceneFacts(scene: Scene | null): [string, string][] | null {
  if (!scene) return null
  const facts: [string, string][] = []
  const timing = scene.timing
  facts.push(['Timing', timing ? `${timing.duration} s, ${cycleText(timing.cycle)}` : 'Still: nothing in it changes over time'])
  const displays = new Map<string, number>()
  let lightLayers = 0
  const sounds: string[] = []
  for (const layer of scene.layers) {
    if ('Display' in layer) displays.set(layer.Display.display, (displays.get(layer.Display.display) ?? 0) + 1)
    else if ('Lights' in layer) lightLayers += 1
    else sounds.push(layer.Sound.sound)
  }
  const layers = [
    ...[...displays].map(([display, count]) => `${count} on ${display}`),
    lightLayers > 0 ? `${lightLayers} on lights` : null,
    sounds.length > 0 ? (sounds.length === 1 ? '1 sound' : `${sounds.length} sounds`) : null,
  ].filter(Boolean)
  facts.push(['Layers', layers.length > 0 ? layers.join(', ') : 'None'])
  const variables = Object.keys(scene.variables ?? {})
  if (variables.length > 0) facts.push(['Variables', variables.join(', ')])
  if (sounds.length > 0) facts.push(['Sounds', [...new Set(sounds)].join(', ')])
  return facts
}

/** How a scene's timing repeats */
function cycleText(cycle: unknown): string {
  if (cycle === 'Once') return 'once'
  if (cycle === 'Forever') return 'over and over'
  const times = (cycle as { Times?: number }).Times
  return times === undefined ? String(cycle) : `${times} times`
}

/** A display as the machine drew it, scaled up to fill its card at a whole multiple so its pixels stay square */
function PixelCanvas(props: { canvas: RenderedCanvas }) {
  let element!: HTMLCanvasElement
  const scale = () => Math.max(1, Math.min(MAX_IMAGE_SCALE, Math.floor(PREVIEW_IMAGE_WIDTH / Math.max(props.canvas.width, 1))))
  createEffect(() => {
    const { width, height, colors } = props.canvas
    element.width = width
    element.height = height
    if (width === 0 || height === 0) return
    element.getContext('2d')!.putImageData(new ImageData(new Uint8ClampedArray(colors), width, height), 0, 0)
  })
  return <canvas ref={element} style={{ width: `${props.canvas.width * scale()}px`, height: `${props.canvas.height * scale()}px` }} />
}

/** An image, which opens bigger in a window of its own when it's clicked */
function ImagePreview(props: { name: string; enlarged: boolean; onEnlarge: (enlarged: boolean) => void }) {
  const info = () => contentImageInfo(props.name)
  // a small image fills the card at a whole multiple of its size, as a DMD's art is small
  const scale = () => {
    const known = info()
    return known ? Math.max(1, Math.min(MAX_IMAGE_SCALE, Math.floor(PREVIEW_IMAGE_WIDTH / known.width))) : 1
  }
  const size = () => {
    const known = info()
    return known ? { width: `${known.width * scale()}px`, height: `${known.height * scale()}px` } : {}
  }
  return (
    <section class="resource-card">
      <div class="resource-card-bar">
        <h3 class="pane-title">Image</h3>
        <Show when={info()}>
          {(known) => (
            <span class="resource-hint">
              {known().width} × {known().height}
              {known().frames > 1 ? `, ${known().frames} frames over ${known().duration.toFixed(2)} s` : ''}
              {scale() > 1 ? `, shown at ${scale()}×` : ''}
            </span>
          )}
        </Show>
      </div>
      <button type="button" class="resource-image" title="Show it bigger" onClick={() => props.onEnlarge(true)}>
        <img src={contentImageUrl(props.name)} alt="" style={size()} />
      </button>
      <ImageDialog name={props.name} open={props.enlarged} onClose={() => props.onEnlarge(false)} />
    </section>
  )
}

/**
 * An image as big as fits the window, at a whole multiple of its size so each of its pixels is the same number of the
 * screen's, as a DMD's art is meant to be seen
 */
function ImageDialog(props: { name: string; open: boolean; onClose: () => void }) {
  const info = () => contentImageInfo(props.name)
  const scale = () => {
    const known = info()
    if (!known) return 1
    const fit = Math.min((window.innerWidth * 0.9) / known.width, (window.innerHeight * 0.8) / known.height)
    return Math.max(1, Math.min(MAX_IMAGE_SCALE, Math.floor(fit)))
  }
  return (
    <Dialog.Root lazyMount unmountOnExit open={props.open} onOpenChange={(details) => !details.open && props.onClose()}>
      <Portal>
        <Dialog.Backdrop class="scene-dialog-backdrop" />
        <Dialog.Positioner class="scene-dialog-positioner">
          <Dialog.Content class="scene-dialog resource-image-dialog">
            <header>
              <Dialog.Title>{props.name}</Dialog.Title>
              <Show when={info()}>{(known) => <span class="resource-hint">{`${known().width} × ${known().height}, shown at ${scale()}×`}</span>}</Show>
            </header>
            <div class="resource-image-large">
              <img src={contentImageUrl(props.name)} alt="" style={info() ? { width: `${info()!.width * scale()}px`, height: `${info()!.height * scale()}px` } : {}} />
            </div>
            <footer>
              <Dialog.CloseTrigger class="resource-button">Close</Dialog.CloseTrigger>
            </footer>
          </Dialog.Content>
        </Dialog.Positioner>
      </Portal>
    </Dialog.Root>
  )
}

/** A font's letters, digits, and marks, a line each so none wraps, and a pixel font at a whole multiple of its size */
function FontPreview(props: { name: string }) {
  return (
    <section class="resource-card">
      <h3 class="pane-title">Letters</h3>
      <div class="resource-font" style={{ 'font-family': fontFamily(props.name), 'font-size': fontPreviewSize(props.name, FONT_CAP_HEIGHT) }}>
        <For each={FONT_SAMPLE}>{(line) => <p>{line}</p>}</For>
      </div>
    </section>
  )
}

/** Asks for a font in the BitFontMaker2 gallery, by a link to it or its id, and adds it to the content folder */
export function AddFontButton(props: { onAdded: (name: string) => void }) {
  const [open, setOpen] = createSignal(false)
  const [typed, setTyped] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const [error, setError] = createSignal<string | null>(null)

  const add = async (e: Event) => {
    e.preventDefault()
    if (!typed().trim() || busy()) return
    setBusy(true)
    setError(null)
    try {
      const name = await addFontFromGallery(typed())
      setOpen(false)
      setTyped('')
      props.onAdded(name)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <button type="button" class="resource-button" onClick={() => setOpen(true)}>
        <icons.Plus aria-hidden="true" /> Add from BitFontMaker2
      </button>
      <Dialog.Root lazyMount unmountOnExit open={open()} onOpenChange={(details) => setOpen(details.open)}>
        <Portal>
          <Dialog.Backdrop class="scene-dialog-backdrop" />
          <Dialog.Positioner class="scene-dialog-positioner">
            <Dialog.Content class="scene-dialog scene-dialog-small">
              <form class="resource-dialog-form" onSubmit={add}>
                <header>
                  <Dialog.Title>Add a font from BitFontMaker2</Dialog.Title>
                </header>
                <Dialog.Description class="resource-hint">
                  Pixel fonts people have made and shared.{' '}
                  <a href={FONT_GALLERY} target="_blank" rel="noreferrer">
                    Browse the gallery <icons.ExternalLink aria-hidden="true" class="resource-inline-icon" />
                  </a>
                  , open a font, and paste its link here. The machine fetches it into the content folder's fonts folder, with where it came from.
                </Dialog.Description>
                <input
                  class="resource-dialog-input"
                  type="text"
                  placeholder="A link, like …/gallery/?id=4440, or its id"
                  value={typed()}
                  onInput={(e) => setTyped(e.currentTarget.value)}
                  spellcheck={false}
                  autocapitalize="off"
                  aria-label="Gallery link or id"
                />
                <Show when={error()}>{(text) => <p class="resource-error">{text()}</p>}</Show>
                <footer>
                  <Dialog.CloseTrigger class="resource-button">Cancel</Dialog.CloseTrigger>
                  <button type="submit" class="resource-button primary" disabled={!typed().trim() || busy()}>
                    {busy() ? 'Adding…' : 'Add font'}
                  </button>
                </footer>
              </form>
            </Dialog.Content>
          </Dialog.Positioner>
        </Portal>
      </Dialog.Root>
    </>
  )
}

function GeneratorPreview(props: { settings: GeneratorSettingInfo[] | undefined; refresh: () => Promise<void> }) {
  onMount(() => {
    if (!props.settings) props.refresh()
  })
  return (
    <section class="resource-card">
      <h3 class="pane-title">Settings</h3>
      <p class="resource-hint">A scene that uses it sets these. It's the app's code, so there's nothing here to change.</p>
      <Show when={props.settings} fallback={<p class="resource-hint">Reading the generator…</p>}>
        {(settings) => (
          <Show when={settings().length > 0} fallback={<p class="resource-hint">It has no settings.</p>}>
            <table class="resource-settings">
              <thead>
                <tr>
                  <th>Setting</th>
                  <th>Default</th>
                  <th>Range</th>
                </tr>
              </thead>
              <tbody>
                <For each={settings()}>
                  {(setting) => (
                    <tr>
                      <td>{setting.name}</td>
                      <td class="mono">{setting.default}</td>
                      <td class="mono">{setting.range ? `${setting.range[0]} to ${setting.range[1]}` : 'any'}</td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </Show>
        )}
      </Show>
    </section>
  )
}

/**
 * Calls `stop` when the connection to the machine is lost, for something playing in the browser: the disconnected
 * overlay covers its controls, so it couldn't be stopped otherwise
 */
function useStopWhenDisconnected(stop: () => void) {
  createEffect(
    on(
      () => machine.connection === 'connected',
      (connected) => {
        if (!connected) stop()
      },
      { defer: true },
    ),
  )
}

/**
 * Space plays or pauses `audio` while nothing that takes typing or pressing has the focus, so a sound can be tried while
 * moving through the list. It's paused when the machine is lost.
 */
function useSpaceToPlay(audio: () => HTMLAudioElement | undefined) {
  useStopWhenDisconnected(() => audio()?.pause())
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== ' ' || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return
    const target = e.target as HTMLElement | null
    if (target?.closest('input, textarea, select, button, a, audio, [contenteditable="true"], [role="dialog"]')) return
    const player = audio()
    if (!player) return
    e.preventDefault()
    if (player.paused) player.play().catch(() => {})
    else player.pause()
  }
  window.addEventListener('keydown', onKey)
  onCleanup(() => window.removeEventListener('keydown', onKey))
}

/** A sound to listen to, which Space plays */
function SoundPlayer(props: { src: string }) {
  let audio: HTMLAudioElement | undefined
  useSpaceToPlay(() => audio)
  return (
    <section class="resource-card">
      <div class="resource-card-bar">
        <h3 class="pane-title">Listen</h3>
        <span class="resource-hint">Space plays it</span>
      </div>
      <audio ref={audio} class="resource-audio" controls preload="metadata" src={props.src} />
    </section>
  )
}

/** A track's settings, each a field left empty for one it doesn't have */
const TEXT_FIELDS = [
  { key: 'artist', label: 'Artist' },
  { key: 'title', label: 'Title' },
] as const

/** Times are seconds into the track, which the playhead can set */
const NUMBER_FIELDS = [
  { key: 'bpm', label: 'BPM', unit: '', playhead: false },
  { key: 'first_beat', label: 'First beat', unit: 's', playhead: true },
  { key: 'loop_start', label: 'Loop start', unit: 's', playhead: true },
  { key: 'loop_end', label: 'Loop end', unit: 's', playhead: true },
  { key: 'gain', label: 'Gain', unit: 'dB', playhead: false },
  { key: 'crossfade', label: 'Crossfade', unit: 's', playhead: false },
] as const

/** How long after the last change to a track's settings they're saved */
const SAVE_AFTER_MS = 600

/** How long before the loop end hearing the loop starts, so the seam comes a moment in */
const SEAM_LEAD = 4

/**
 * A music track to listen to, and its settings to change. The loop can be heard here, in the browser, going round from
 * a few seconds before its end to its start with no gap; a crossfade between loops is only heard on the machine.
 */
function TrackEditor(props: { name: string }) {
  const [read] = createResource(() => props.name, readTrack)
  const saved = () => read()?.track
  const [draft, setDraft] = createStore<Track>({})
  const [error, setError] = createSignal<string | null>(null)
  const [saving, setSaving] = createSignal(false)
  // the settings as last written or read, to tell a change from what's there
  const [written, setWritten] = createSignal<string | null>(null)
  let audio: HTMLAudioElement | undefined
  useSpaceToPlay(() => audio)

  // the draft starts as what's saved, once that's been read
  createEffect(
    on(read, (track) => {
      if (!track) return
      setDraft(reconcile(structuredClone(track.track)))
      setWritten(JSON.stringify(clean(track.track)))
    }),
  )

  // every field read, so a change to any of them is seen
  const current = () => JSON.stringify(clean({ ...draft }))

  const save = async () => {
    const text = current()
    if (text === written() || saving()) return
    setSaving(true)
    setError(null)
    try {
      await saveTrack(props.name, JSON.parse(text))
      setWritten(text)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
    // changed again while it was being written
    if (current() !== written() && !error()) save()
  }

  // a change is written a moment after the last one, so a number isn't saved digit by digit as it's typed
  let pending: ReturnType<typeof setTimeout> | undefined
  createEffect(
    on(current, () => {
      if (!read() || current() === written()) return
      clearTimeout(pending)
      pending = setTimeout(save, SAVE_AFTER_MS)
    }),
  )
  // one still waiting is written on the way out, to another track or tab
  onCleanup(() => {
    if (pending === undefined) return
    clearTimeout(pending)
    save()
  })

  const decoded = useTrackAudio(() => props.name)
  const loop = useLoopAudition(() => decoded())
  useStopWhenDisconnected(() => loop.stop())

  // the loop as the machine plays it, crossfade and all, over the game's music until it's stopped
  const [onMachine, setOnMachine] = createSignal(false)
  const stopOnMachine = () => {
    if (onMachine()) sendToMachine({ type: 'EndAudition' })
    setOnMachine(false)
  }
  const playOnMachine = async () => {
    loop.stop()
    audio?.pause()
    // the machine plays what's saved, so a change still waiting is written first
    clearTimeout(pending)
    pending = undefined
    await save()
    const end = Math.min(draft.loop_end ?? Infinity, decoded()?.duration ?? Infinity)
    if (!Number.isFinite(end)) return
    // the next pass fades in over the crossfade before the loop end, so it starts a few seconds before that
    const from = Math.max(draft.loop_start ?? 0, end - (draft.crossfade ?? 0) - SEAM_LEAD, 0)
    sendToMachine({ type: 'AuditionMusic', track: props.name, from })
    setOnMachine(true)
  }
  createEffect(on(() => machine.connection === 'connected', (connected) => connected || setOnMachine(false), { defer: true }))
  onCleanup(stopOnMachine)

  const [analysis, { refetch: readAgain }] = createResource(() => props.name, readAnalysis)
  const [analyzing, setAnalyzing] = createSignal(false)
  const [analysisError, setAnalysisError] = createSignal<string | null>(null)
  const analyze = async () => {
    setAnalyzing(true)
    setAnalysisError(null)
    try {
      await analyzeTrack(props.name)
      const tempo = (await readAgain())?.tempo
      // what it found fills what's empty, and never replaces what's been set
      if (tempo && draft.bpm === undefined) setDraft('bpm', likelyBpm(tempo.bpm))
      if (tempo && draft.first_beat === undefined) setDraft('first_beat', round(tempo.first_beat))
    } catch (err) {
      setAnalysisError(err instanceof Error ? err.message : String(err))
    } finally {
      setAnalyzing(false)
    }
  }
  /** What the analysis is, for its button and the note beside it */
  const analysisState = () => (analysis.loading ? 'reading' : analysis.error ? 'unreadable' : !analysis() ? 'none' : analysis()!.current ? 'current' : 'stale')

  /** The artist and title the file name reads as, if it's named `Artist - Title` */
  const fromFileName = createMemo(() => artistAndTitle(props.name))

  /** Where the playhead is: going round the loop while that's heard, or else where the player is */
  const position = () => loop.position() ?? audio?.currentTime ?? null

  const reading = () => (read.error ? <p class="resource-error">{String(read.error)}</p> : <p class="resource-hint">Reading the track…</p>)

  return (
    <Show when={saved()} fallback={reading()}>
      <section class="resource-card">
        <div class="resource-card-bar">
          <h3 class="pane-title">Listen</h3>
          <button
            type="button"
            class="resource-button"
            classList={{ active: loop.playing() }}
            disabled={!decoded()}
            onClick={() => (loop.playing() ? loop.stop() : (stopOnMachine(), audio?.pause(), loop.play(draft)))}
            title="Plays from a few seconds before the loop end, round to the loop start, and on, here with no gap"
          >
            {loop.playing() ? 'Stop the loop' : decoded.loading ? 'Loading…' : 'Hear the loop'}
          </button>
          <button
            type="button"
            class="resource-button"
            classList={{ active: onMachine() }}
            disabled={machine.connection !== 'connected' || (!decoded() && draft.loop_end === undefined)}
            onClick={() => (onMachine() ? stopOnMachine() : playOnMachine())}
            title="Plays it on the machine's speakers from a few seconds before the loop end, so the crossfade into the loop start is heard as a game hears it. It plays over the game's music until it's stopped."
          >
            {onMachine() ? 'Stop on the machine' : 'Hear on the machine'}
          </button>
        </div>
        <audio ref={audio} class="resource-audio" controls preload="metadata" src={musicUrl(props.name)} />
        <Show when={decoded.error}>
          <p class="resource-error">The track couldn't be loaded to show or hear its loop</p>
        </Show>
        <TrackWaveform
          buffer={decoded() ?? null}
          track={draft}
          onChange={(marker, seconds) => setDraft(marker, seconds)}
          position={position}
          onSeek={(seconds) => {
            loop.stop()
            if (audio) audio.currentTime = seconds
          }}
          analysis={analysis.error ? null : (analysis() ?? null)}
        />
        <p class="resource-hint">
          Space plays it. Scroll on the waveform to zoom, drag to move along it, and drag a marker to set it; loop points snap to the beat unless Alt is
          held. The loop goes round here with no gap; hear it on the machine for the crossfade between loops.
        </p>
      </section>
      <section class="resource-card">
        <div class="resource-card-bar">
          <h3 class="pane-title">Analysis</h3>
          <button type="button" class="resource-button" disabled={analyzing() || analysisState() === 'reading'} onClick={analyze}>
            <Show when={analyzing()}>
              <span class="resource-spinner" aria-hidden="true" />
            </Show>
            {analyzing() ? 'Analyzing…' : analysisState() === 'none' ? 'Analyze' : 'Analyze again'}
          </button>
        </div>
        <p class="resource-hint" classList={{ 'resource-warning': analysisState() === 'stale' }}>
          {analyzing()
            ? 'The machine is decoding the whole track, which takes a while for a long one.'
            : {
                reading: 'Reading its analysis…',
                unreadable: `Its analysis file can't be read: ${String(analysis.error)}. Analyzing it again replaces the file.`,
                none: "Not analyzed yet. Scenes can only follow this track's loudness and bands once it has been.",
                current: 'Analyzed: its loudness, and the loudness of each octave, which any band scenes follow comes from. Turn bands on below the waveform to see them. Its tempo is detected too.',
                stale: 'The track has changed since it was analyzed, so its analysis is out of date.',
              }[analysisState()]}
        </p>
        <Show when={analysisError()}>{(text) => <p class="resource-error">{text()}</p>}</Show>
        <Show when={analysis.error ? null : analysis()?.tempo}>
          {(tempo) => {
            const precise = () => roundBpm(tempo().bpm)
            const rounded = () => Math.round(tempo().bpm)
            // the tempo it most likely is: a whole number when it's that close to one, as one made in a DAW is
            const bpm = () => likelyBpm(tempo().bpm)
            const firstBeat = () => round(tempo().first_beat)
            const unsure = () => tempo().confidence < UNSURE
            return (
              <div class="resource-detected">
                <div class="resource-detected-bar">
                  <span class="resource-field-label">Detected</span>
                  <button type="button" class="resource-button" disabled={draft.bpm === bpm() && draft.first_beat === firstBeat()} onClick={() => setDraft({ bpm: bpm(), first_beat: firstBeat() })}>
                    Use both
                  </button>
                </div>
                <div class="resource-detected-row">
                  <span class="resource-detected-label">BPM</span>
                  <span class="resource-detected-value">{precise()}</span>
                  <button type="button" class="resource-button" disabled={draft.bpm === precise()} onClick={() => setDraft('bpm', precise())}>
                    Use
                  </button>
                  <Show when={rounded() !== precise()}>
                    <button
                      type="button"
                      class="resource-button"
                      title="A track made in a DAW is usually at a whole number of beats a minute, and the grid drifts off the beat over a song at the wrong one"
                      disabled={draft.bpm === rounded()}
                      onClick={() => setDraft('bpm', rounded())}
                    >
                      Use {rounded()}
                    </button>
                  </Show>
                  <span class="resource-detected-also">
                    <button type="button" class="resource-button" title="The detected tempo was twice what it should be" disabled={draft.bpm === likelyBpm(tempo().bpm / 2)} onClick={() => setDraft('bpm', likelyBpm(tempo().bpm / 2))}>
                      Half: {likelyBpm(tempo().bpm / 2)}
                    </button>
                    <button type="button" class="resource-button" title="The detected tempo was half what it should be" disabled={draft.bpm === likelyBpm(tempo().bpm * 2)} onClick={() => setDraft('bpm', likelyBpm(tempo().bpm * 2))}>
                      Double: {likelyBpm(tempo().bpm * 2)}
                    </button>
                  </span>
                </div>
                <div class="resource-detected-row">
                  <span class="resource-detected-label">First beat</span>
                  <span class="resource-detected-value">{firstBeat()} s</span>
                  <button type="button" class="resource-button" disabled={draft.first_beat === firstBeat()} onClick={() => setDraft('first_beat', firstBeat())}>
                    Use
                  </button>
                </div>
                <p class="resource-hint" classList={{ 'resource-warning': unsure() }}>
                  {unsure()
                    ? "It's unsure of this one, so check it by ear against the beat lines."
                    : 'A tempo can come out half or twice what it should, so check it by ear against the beat lines.'}
                </p>
              </div>
            )
          }}
        </Show>
      </section>
      <form class="resource-card resource-track" onSubmit={(e) => e.preventDefault()}>
        <div class="resource-card-bar">
          <h3 class="pane-title">Settings</h3>
          <span class="resource-hint">{saving() ? 'Saving…' : ''}</span>
        </div>
        <Show when={read()?.unreadable}>
          {(why) => (
            <p class="resource-error">
              Its settings file can't be read, so the machine plays it without settings: {why()}. Changing a setting here
              replaces the file.
            </p>
          )}
        </Show>
        <For each={TEXT_FIELDS}>
          {(field) => (
            <label class="resource-field">
              <span class="resource-field-label">{field.label}</span>
              <input
                type="text"
                value={draft[field.key] ?? ''}
                placeholder={fromFileName()?.[field.key]}
                onInput={(e) => setDraft(field.key, e.currentTarget.value || undefined)}
              />
            </label>
          )}
        </For>
        <Show when={fromFileName() && (!draft.artist || !draft.title) ? fromFileName() : null}>
          {(guess) => (
            <p class="resource-hint resource-guess">
              <span>
                The file name reads as {guess().title} by {guess().artist}.
              </span>
              <button
                type="button"
                class="resource-button"
                onClick={() => setDraft({ artist: draft.artist || guess().artist, title: draft.title || guess().title })}
                title="Fills in what's empty from the file name, as Artist - Title"
              >
                Use file name
              </button>
            </p>
          )}
        </Show>
        <For each={NUMBER_FIELDS}>
          {(field) => (
            <label class="resource-field">
              <span class="resource-field-label">{field.label}</span>
              <span class="resource-number">
                <input
                  type="number"
                  step="any"
                  value={draft[field.key] ?? ''}
                  onInput={(e) => {
                    const value = e.currentTarget.valueAsNumber
                    setDraft(field.key, Number.isFinite(value) ? value : undefined)
                  }}
                />
                <span class="resource-unit">{field.unit}</span>
                <Show when={field.playhead}>
                  <button type="button" class="resource-button" title="Set to where the player above is" onClick={() => audio && setDraft(field.key, round(audio.currentTime))}>
                    Here
                  </button>
                </Show>
                <Show when={field.key === 'bpm'}>
                  <a class="resource-button" href={bpmSearch(props.name, draft)} target="_blank" rel="noreferrer" title="Searches the web for the track's BPM, by its artist and title">
                    Look up
                  </a>
                </Show>
              </span>
            </label>
          )}
        </For>
        <Show when={error()}>{(text) => <p class="resource-error">{text()}</p>}</Show>
        <p class="resource-hint">
          A change is saved as it's made, to a settings file beside the track. A field left empty is one the track doesn't have. The
          machine uses the settings the next time it plays the track.
        </p>
      </form>
    </Show>
  )
}

/**
 * A music track decoded in the browser, for its waveform and for hearing its loop. It's read when the track is opened,
 * as the waveform shows it straight away.
 */
function useTrackAudio(name: () => string) {
  const [buffer] = createResource(name, async (name) => {
    const response = await fetch(musicUrl(name))
    if (!response.ok) throw new Error("The track couldn't be loaded")
    // decoded off any context that plays, so it doesn't need to have been started
    return new OfflineAudioContext(1, 1, 44100).decodeAudioData(await response.arrayBuffer())
  })
  return buffer
}

/** Plays a track's loop in the browser, which goes round with no gap at the loop points as the machine's does */
function useLoopAudition(buffer: () => AudioBuffer | undefined) {
  const [playing, setPlaying] = createSignal(false)
  let context: AudioContext | null = null
  let source: AudioBufferSourceNode | null = null
  // where it started, for saying where it is
  let started: { at: number; from: number; start: number; end: number } | null = null

  const stop = () => {
    source?.stop()
    source = null
    started = null
    setPlaying(false)
  }

  const play = (track: Track) => {
    const decoded = buffer()
    if (!decoded) return
    context ??= new AudioContext()
    const end = Math.min(track.loop_end ?? decoded.duration, decoded.duration)
    const start = Math.min(track.loop_start ?? 0, end)
    const gain = context.createGain()
    gain.gain.value = 10 ** ((track.gain ?? 0) / 20)
    gain.connect(context.destination)
    source = context.createBufferSource()
    source.buffer = decoded
    source.loop = true
    source.loopStart = start
    source.loopEnd = end
    source.connect(gain)
    source.onended = () => setPlaying(false)
    const from = Math.max(start, end - SEAM_LEAD)
    source.start(0, from)
    started = { at: context.currentTime, from, start, end }
    setPlaying(true)
  }

  /** Where in the track it is, going round the loop, or `null` while it isn't playing */
  const position = () => {
    if (!started || !context) return null
    const { at, from, start, end } = started
    const reached = from + (context.currentTime - at)
    return reached < end || end <= start ? reached : start + ((reached - end) % (end - start))
  }

  onCleanup(() => {
    stop()
    context?.close()
  })

  return { play, stop, playing, position }
}

/** A track with the fields it doesn't have left out, as its file leaves them out */
function clean(track: Track): Track {
  return Object.fromEntries(Object.entries(track).filter(([, value]) => value !== undefined && value !== null && value !== '')) as Track
}

/**
 * The artist and title a track's file name reads as, named `Artist - Title.mp3`, or `artist-title.mp3` without the
 * spaces: split at the first dash, with underscores read as spaces. `null` for one without a dash.
 */
function artistAndTitle(name: string): { artist: string; title: string } | null {
  const stem = (name.split('/').pop() ?? name).replace(/\.[^.]+$/, '').replace(/_/g, ' ')
  const dash = stem.includes(' - ') ? ' - ' : '-'
  const at = stem.indexOf(dash)
  if (at < 0) return null
  const [artist, title] = [stem.slice(0, at).trim(), stem.slice(at + dash.length).trim()]
  return artist && title ? { artist, title } : null
}

/** A web search for the BPM of track `name`, by its artist and title, or its file name without a title */
function bpmSearch(name: string, track: Track): string {
  const title = track.title || (name.split('/').pop() ?? name).replace(/\.[^.]+$/, '')
  const query = [track.artist, title, 'bpm'].filter(Boolean).join(' ')
  return `https://www.google.com/search?q=${encodeURIComponent(query)}`
}


/** How sure a detected tempo is, below which it's worth checking by ear first, as frontbox-gfx's `DetectedTempo` has it */
const UNSURE = 0.3
