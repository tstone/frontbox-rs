import { Menu } from '@ark-ui/solid/menu'
import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from 'solid-js'
import { Portal } from 'solid-js/web'
import type { TrackAnalysis } from '../../state/resources'
import { bandCurve, PRESET_BANDS, type PresetBand } from '../../lib/bands'
import type { Track } from '../../types/generated/Track'

/** The markers that can be dragged along the waveform, by the setting each is */
type Marker = 'first_beat' | 'loop_start' | 'loop_end'

/** Samples to a bucket of the overview's peaks, which a view zoomed out past a sample a pixel draws from */
const BUCKET = 256

/** How close the pointer has to be to a marker to take it, in pixels */
const MARKER_REACH = 6

/** How far the pointer has to move for a press to drag the view rather than put the playhead there, in pixels */
const DRAG_START = 3

/** The fewest pixels between beat lines for them to be drawn, and between bar lines */
const MIN_BEAT_GAP = 5
const MIN_BAR_GAP = 6

/** How much of the track a close-up on a marker or an end shows, in seconds */
const CLOSE_UP = 0.25

/** Each marker, by the setting it is, as the view menu names it */
const MARKERS: { marker: Marker; label: string }[] = [
  { marker: 'first_beat', label: 'First beat' },
  { marker: 'loop_start', label: 'Loop start' },
  { marker: 'loop_end', label: 'Loop end' },
]

/** The shortest stretch of the track the view zooms in to, in seconds */
const MIN_SPAN = 0.05

/** What of an analysis can be drawn over the waveform: its loudness, or one of the preset bands */
type CurveName = 'Loudness' | PresetBand

/** The color each is drawn in */
const CURVE_COLORS: Record<CurveName, string> = {
  Loudness: '#d8d8d8',
  Kick: '#ff6369',
  Bass: '#ff9f43',
  LowMid: '#c792ff',
  Snare: '#5bd66f',
  Presence: '#4fd8f0',
  Hats: '#ffd23f',
}

/** How each is drawn over the waveform, in the order of their buttons */
const CURVES: { name: CurveName; label: string; color: string }[] = [
  { name: 'Loudness', label: 'Loudness', color: CURVE_COLORS.Loudness },
  ...PRESET_BANDS.map(({ band, label }) => ({ name: band, label, color: CURVE_COLORS[band] })),
]

/** How strongly the waveform is drawn while a curve is over it, so the curve stands out */
const WAVEFORM_UNDER_CURVES = 0.35

/** The dark edge each curve is drawn over */
const CURVE_EDGE = 'rgba(0, 0, 0, 0.75)'

/** The beats a bar is counted in, as the scene editor counts them */
const BEATS_PER_BAR = 4

/**
 * A music track's waveform, to set its loop and first beat against: they're marked on it, and dragged there. A wheel
 * zooms in where the pointer is, down to the samples, and a drag moves along it. A click puts the playhead there.
 * With a tempo, its beats and bars are lines down it, and the loop points snap to them unless Alt is held. Its analysis,
 * once there is one, is drawn over it.
 */
export default function TrackWaveform(props: {
  buffer: AudioBuffer | null
  track: Track
  onChange: (marker: Marker, seconds: number) => void
  /** Where the playhead is, in seconds into the track */
  position: () => number | null
  onSeek: (seconds: number) => void
  analysis: TrackAnalysis | null
}) {
  let canvas!: HTMLCanvasElement
  let playhead!: HTMLSpanElement
  const [width, setWidth] = createSignal(0)
  const [start, setStart] = createSignal(0)
  const [span, setSpan] = createSignal(0)
  const [shown, setShown] = createSignal<ReadonlySet<CurveName>>(new Set(['Kick']))
  const duration = () => props.buffer?.duration ?? 0

  /** The values of each curve shown, worked out from the octaves once for each band that's turned on */
  const curveValues = createMemo(() => {
    const values = new Map<CurveName, Float32Array>()
    const analysis = props.analysis
    if (!analysis) return values
    for (const name of shown()) values.set(name, name === 'Loudness' ? analysis.loudness : bandCurve(analysis.octaves, name))
    return values
  })

  // the whole track, once it's there
  createEffect(() => {
    if (props.buffer) {
      setStart(0)
      setSpan(props.buffer.duration)
    }
  })

  /** The track as one channel, and the lowest and highest of each bucket of it, for drawing zoomed out */
  const peaks = createMemo(() => {
    const buffer = props.buffer
    if (!buffer) return null
    const mono = new Float32Array(buffer.length)
    for (let channel = 0; channel < buffer.numberOfChannels; channel++) {
      const samples = buffer.getChannelData(channel)
      for (let index = 0; index < samples.length; index++) mono[index] += samples[index] / buffer.numberOfChannels
    }
    const buckets = Math.ceil(mono.length / BUCKET)
    const [low, high] = [new Float32Array(buckets), new Float32Array(buckets)]
    for (let bucket = 0; bucket < buckets; bucket++) {
      let [least, most] = [Infinity, -Infinity]
      for (let index = bucket * BUCKET; index < Math.min((bucket + 1) * BUCKET, mono.length); index++) {
        least = Math.min(least, mono[index])
        most = Math.max(most, mono[index])
      }
      low[bucket] = least
      high[bucket] = most
    }
    return { mono, low, high, rate: buffer.sampleRate }
  })

  const timeAt = (x: number) => start() + (x / width()) * span()
  const xAt = (seconds: number) => ((seconds - start()) / span()) * width()

  /** Seconds a beat lasts, and where they're counted from, for a track with a tempo */
  const beats = () => {
    const bpm = props.track.bpm
    return bpm && bpm > 0 ? { beat: 60 / bpm, first: props.track.first_beat ?? 0 } : null
  }

  /** The beat nearest `seconds`, for a track with a tempo */
  const nearestBeat = (seconds: number) => {
    const grid = beats()
    return grid ? grid.first + Math.round((seconds - grid.first) / grid.beat) * grid.beat : seconds
  }

  /** Keeps the view within the track, and no shorter than [`MIN_SPAN`] */
  const setView = (from: number, length: number) => {
    const whole = duration()
    const kept = Math.min(Math.max(length, Math.min(MIN_SPAN, whole)), whole)
    setSpan(kept)
    setStart(Math.min(Math.max(from, 0), whole - kept))
  }

  /** Zooms by `by` around `at` seconds, which stays under the pointer */
  const zoom = (by: number, at = start() + span() / 2) => {
    const length = span() * by
    setView(at - ((at - start()) / span()) * length, length)
  }

  /** Zooms by `by` around the playhead, which is what's being looked at, or else the middle of the view */
  const zoomButton = (by: number) => {
    const at = props.position()
    zoom(by, at !== null && at >= start() && at <= start() + span() ? at : undefined)
  }

  /** The stretches of the track the view can be put on at once: all of it, its ends, and each marker that's set */
  const views = () => {
    const whole = duration()
    const around = (seconds: number) => [seconds - CLOSE_UP / 2, CLOSE_UP] as const
    const markers = MARKERS.flatMap(({ marker, label }) => {
      const at = props.track[marker]
      return at === null || at === undefined ? [] : [{ value: marker, label, view: around(at) }]
    })
    return [
      { value: 'whole', label: 'Whole track', view: [0, whole] as const },
      { value: 'beginning', label: `Beginning (first ${CLOSE_UP} s)`, view: [0, CLOSE_UP] as const },
      { value: 'ending', label: `Ending (last ${CLOSE_UP} s)`, view: [whole - CLOSE_UP, CLOSE_UP] as const },
      ...markers,
    ]
  }

  createEffect(() => draw())

  function draw() {
    const data = peaks()
    const [w, h] = [width(), canvas?.clientHeight ?? 0]
    // read whatever's drawn, so a change to any of it draws again
    const [from, length, track, analysis] = [start(), span(), { ...props.track }, props.analysis]
    if (!canvas || w === 0 || h === 0) return
    const ratio = window.devicePixelRatio || 1
    canvas.width = Math.round(w * ratio)
    canvas.height = Math.round(h * ratio)
    const context = canvas.getContext('2d')!
    context.setTransform(ratio, 0, 0, ratio, 0, 0)
    context.clearRect(0, 0, w, h)
    const style = getComputedStyle(canvas)
    const color = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback
    if (!data || length <= 0) return

    // what's outside the loop is shaded, as it's played only the first time or not at all
    const loopFrom = xAt(track.loop_start ?? 0)
    const loopTo = xAt(Math.min(track.loop_end ?? duration(), duration()))
    context.fillStyle = color('--waveform-outside', 'rgba(0, 0, 0, 0.35)')
    context.fillRect(0, 0, Math.max(loopFrom, 0), h)
    context.fillRect(Math.min(loopTo, w), 0, w, h)

    // beats and bars
    const grid = beats()
    if (grid) {
      const beatGap = (grid.beat / length) * w
      const barGap = beatGap * BEATS_PER_BAR
      const firstIndex = Math.ceil((from - grid.first) / grid.beat)
      const lastIndex = Math.floor((from + length - grid.first) / grid.beat)
      for (let index = firstIndex; index <= lastIndex; index++) {
        const bar = ((index % BEATS_PER_BAR) + BEATS_PER_BAR) % BEATS_PER_BAR === 0
        if (bar ? barGap < MIN_BAR_GAP : beatGap < MIN_BEAT_GAP) continue
        context.fillStyle = color(bar ? '--waveform-bar' : '--waveform-beat', bar ? 'rgba(255,255,255,0.22)' : 'rgba(255,255,255,0.09)')
        context.fillRect(Math.round(xAt(grid.first + index * grid.beat)), 0, 1, h)
      }
    }

    // the waveform, each column from its lowest to its highest. Faded under any curve drawn over it, so the curve reads.
    const drawn = curveValues()
    const curvesShown = drawn.size > 0
    context.fillStyle = color('--waveform', '#6f8fbf')
    context.globalAlpha = curvesShown ? WAVEFORM_UNDER_CURVES : 1
    const middle = h / 2
    const perPixel = (length * data.rate) / w
    for (let x = 0; x < w; x++) {
      const [first, last] = [Math.floor(timeAt(x) * data.rate), Math.floor(timeAt(x + 1) * data.rate)]
      let [least, most] = [Infinity, -Infinity]
      if (perPixel >= BUCKET) {
        for (let bucket = Math.floor(first / BUCKET); bucket <= Math.min(Math.floor(last / BUCKET), data.low.length - 1); bucket++) {
          least = Math.min(least, data.low[bucket])
          most = Math.max(most, data.high[bucket])
        }
      } else {
        for (let index = Math.max(first, 0); index <= Math.min(Math.max(last, first), data.mono.length - 1); index++) {
          least = Math.min(least, data.mono[index])
          most = Math.max(most, data.mono[index])
        }
      }
      if (least > most) continue
      const top = middle - most * middle
      context.fillRect(x, top, 1, Math.max(middle - least * middle - top, 1))
    }
    context.globalAlpha = 1

    // the analysis, each curve from the bottom at none to the top at its loudest, over a dark edge so it reads over the
    // waveform wherever it crosses it
    if (analysis) {
      context.lineJoin = 'round'
      for (const { name, color: stroke } of CURVES) {
        const values = drawn.get(name)
        if (!values) continue
        context.beginPath()
        for (let x = 0; x <= w; x++) {
          const value = values[Math.min(Math.max(Math.round(timeAt(x) * analysis.rate), 0), values.length - 1)] ?? 0
          const y = h - value * (h - 3) - 1.5
          if (x === 0) context.moveTo(x, y)
          else context.lineTo(x, y)
        }
        context.strokeStyle = CURVE_EDGE
        context.lineWidth = 3.5
        context.stroke()
        context.strokeStyle = stroke
        context.lineWidth = 1.5
        context.stroke()
      }
    }

    // the markers, over everything
    const marker = (seconds: number | null | undefined, stroke: string, label: string) => {
      if (seconds === null || seconds === undefined) return
      const x = Math.round(xAt(seconds))
      if (x < -20 || x > w + 20) return
      context.fillStyle = stroke
      context.fillRect(x, 0, 1, h)
      context.font = '10px system-ui, sans-serif'
      context.fillText(label, x + 3, 11)
    }
    marker(track.first_beat, color('--waveform-first-beat', '#f5a524'), 'First beat')
    marker(track.loop_start, color('--waveform-loop', '#4cc38a'), 'Loop start')
    marker(track.loop_end, color('--waveform-loop', '#4cc38a'), 'Loop end')
  }

  // the playhead moves every frame, so it's an element over the canvas rather than drawn on it
  onMount(() => {
    let frame = requestAnimationFrame(function move() {
      const at = props.position()
      const x = at === null ? -1 : xAt(at)
      playhead.style.display = at === null || x < 0 || x > width() ? 'none' : 'block'
      playhead.style.left = `${x}px`
      frame = requestAnimationFrame(move)
    })
    onCleanup(() => cancelAnimationFrame(frame))

    const observer = new ResizeObserver(() => setWidth(canvas.clientWidth))
    observer.observe(canvas)
    onCleanup(() => observer.disconnect())

    // not passive, as the page mustn't scroll while the wheel zooms
    const onWheel = (e: WheelEvent) => {
      if (!props.buffer) return
      e.preventDefault()
      const x = e.clientX - canvas.getBoundingClientRect().left
      if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
        setView(start() + ((e.shiftKey ? e.deltaY : e.deltaX) / width()) * span(), span())
      } else {
        zoom(Math.exp(e.deltaY * 0.002), timeAt(x))
      }
    }
    canvas.addEventListener('wheel', onWheel, { passive: false })
    onCleanup(() => canvas.removeEventListener('wheel', onWheel))
  })

  /** The marker under `x`, nearest first */
  const markerAt = (x: number): Marker | null => {
    const near = (['first_beat', 'loop_start', 'loop_end'] as const)
      .map((marker) => ({ marker, gap: Math.abs(xAt(props.track[marker] ?? Number.NaN) - x) }))
      .filter(({ gap }) => gap <= MARKER_REACH)
      .sort((a, b) => a.gap - b.gap)
    return near[0]?.marker ?? null
  }

  let press: { x: number; start: number; marker: Marker | null; moved: boolean } | null = null
  const onPointerDown = (e: PointerEvent) => {
    if (!props.buffer || e.button !== 0) return
    const x = e.clientX - canvas.getBoundingClientRect().left
    canvas.setPointerCapture(e.pointerId)
    press = { x, start: start(), marker: markerAt(x), moved: false }
  }
  const onPointerMove = (e: PointerEvent) => {
    const x = e.clientX - canvas.getBoundingClientRect().left
    if (!press) {
      canvas.style.cursor = markerAt(x) ? 'ew-resize' : 'grab'
      return
    }
    if (!press.moved && Math.abs(x - press.x) < DRAG_START) return
    press.moved = true
    if (press.marker) {
      const at = Math.min(Math.max(timeAt(x), 0), duration())
      // a loop point lands on a beat, unless Alt is held to put it between them
      const snapped = press.marker !== 'first_beat' && !e.altKey ? nearestBeat(at) : at
      props.onChange(press.marker, Math.round(snapped * 1000) / 1000)
    } else {
      setView(press.start - ((x - press.x) / width()) * span(), span())
    }
  }
  const onPointerUp = (e: PointerEvent) => {
    if (press && !press.moved) props.onSeek(Math.min(Math.max(timeAt(press.x), 0), duration()))
    press = null
    canvas.releasePointerCapture(e.pointerId)
  }

  const toggle = (analysis: CurveName) => {
    const next = new Set(shown())
    if (!next.delete(analysis)) next.add(analysis)
    setShown(next)
  }

  return (
    <div class="track-waveform">
      <div class="track-waveform-view">
        <canvas ref={canvas} class="track-waveform-canvas" onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={() => (press = null)} />
        <span ref={playhead} class="track-waveform-playhead" aria-hidden="true" />
        <Show when={!props.buffer}>
          <p class="track-waveform-loading">Loading the waveform…</p>
        </Show>
      </div>
      <div class="track-waveform-bar">
        <button type="button" class="resource-button" disabled={!props.buffer} onClick={() => zoomButton(0.5)} title="Zoom in around the playhead">
          +
        </button>
        <button type="button" class="resource-button" disabled={!props.buffer} onClick={() => zoomButton(2)} title="Zoom out around the playhead">
          −
        </button>
        <Menu.Root
          positioning={{ placement: 'bottom-start' }}
          onSelect={(details) => {
            const chosen = views().find((each) => each.value === details.value)
            if (chosen) setView(chosen.view[0], chosen.view[1])
          }}
        >
          <Menu.Trigger class="resource-button" disabled={!props.buffer}>
            Show…
          </Menu.Trigger>
          <Portal>
            <Menu.Positioner>
              <Menu.Content class="track-waveform-menu">
                <For each={views()}>
                  {(view, index) => (
                    <>
                      {/* the markers are set apart from the track's own stretches */}
                      <Show when={index() === 3}>
                        <Menu.Separator />
                      </Show>
                      <Menu.Item value={view.value}>
                        <Menu.ItemText>{view.label}</Menu.ItemText>
                      </Menu.Item>
                    </>
                  )}
                </For>
              </Menu.Content>
            </Menu.Positioner>
          </Portal>
        </Menu.Root>
        <span class="resource-hint">
          {start().toFixed(2)} – {(start() + span()).toFixed(2)} s
        </span>
        <Show when={props.analysis}>
          <span class="track-waveform-curves">
            <For each={CURVES}>
              {(curve) => (
                <button
                  type="button"
                  class="resource-button track-waveform-curve"
                  classList={{ active: shown().has(curve.name) }}
                  style={{ '--curve': curve.color }}
                  aria-pressed={shown().has(curve.name)}
                  onClick={() => toggle(curve.name)}
                >
                  {curve.label}
                </button>
              )}
            </For>
          </span>
        </Show>
      </div>
    </div>
  )
}
