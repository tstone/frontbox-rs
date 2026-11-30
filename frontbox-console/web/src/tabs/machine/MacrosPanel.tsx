import { Menu } from '@ark-ui/solid/menu'
import { createMemo, createSignal, For, Index, onMount, Show } from 'solid-js'
import { Portal } from 'solid-js/web'
import { createStore, produce, unwrap } from 'solid-js/store'
import {
  ChevronLeft,
  CircleDot,
  Crosshair,
  GripVertical,
  Hourglass,
  ListVideo,
  MousePointerClick,
  Play,
  Plus,
  Square,
  ToggleLeft,
  ToggleRight,
  Trash,
  X,
  Zap,
} from '../../components/icons'
import { shortName } from '../../lib/format'
import { machine } from '../../state/console'
import {
  deleteMacro,
  macroName,
  macros,
  macrosFailed,
  macroTitle,
  playMacro,
  recording,
  refreshMacros,
  saveMacro,
  startRecording,
  stepLength,
  stopMacros,
  stopRecording,
} from '../../state/macros'
import { cancelPicking, pickHardware, type PickedKind, picking as pickingHardware } from '../../state/hardwarePick'
import type { Macro } from '../../types/generated/Macro'
import type { MacroAction } from '../../types/generated/MacroAction'
import type { MacroStep } from '../../types/generated/MacroStep'
import './MacrosPanel.css'

type ActionKind = 'Hit' | 'Close' | 'Open' | 'WaitForEvent' | 'WaitForDriver' | 'PlayMacro'
/** Each kind of step, in groups set apart in the menu of them: what's done to switches, waits, and other macros */
const ACTIONS: { kind: ActionKind; label: string; icon: typeof Zap; group: 'switch' | 'wait' | 'macro' }[] = [
  { kind: 'Hit', label: 'Hit switch', icon: MousePointerClick, group: 'switch' },
  { kind: 'Close', label: 'Close switch', icon: ToggleRight, group: 'switch' },
  { kind: 'Open', label: 'Open switch', icon: ToggleLeft, group: 'switch' },
  { kind: 'WaitForEvent', label: 'Wait for event', icon: Hourglass, group: 'wait' },
  { kind: 'WaitForDriver', label: 'Wait for driver', icon: Zap, group: 'wait' },
  { kind: 'PlayMacro', label: 'Play macro', icon: ListVideo, group: 'macro' },
]

/**
 * When a step starts: `ms` from the start of the macro, or with `afterWait`, from when the last step before it that takes
 * as long as the machine does (a wait, or a macro with one) ended
 */
type StepTime = { ms: number; afterWait: boolean }
const DEFAULT_HOLD_MS = 100
const DEFAULT_TIMEOUT_MS = 5000

const SWITCH_NAMES = 'macro-switch-names'
const DRIVER_NAMES = 'macro-driver-names'
const EVENT_NAMES = 'macro-event-names'

/** A macro open in the editor: the name it was saved by, if it was, and what it is now */
type Draft = { savedAs: string | null; title: string; definition: Macro }

/** The Machine tab's macros: playing them, recording them, and editing their steps */
export default function MacrosPanel() {
  const [draft, setDraft] = createSignal<Draft | null>(null)
  onMount(refreshMacros)

  return (
    <div class="macros-panel">
      <Show when={draft()} keyed fallback={<MacroList open={setDraft} />}>
        {(open) => <MacroEditor draft={open} close={() => setDraft(null)} />}
      </Show>
      <datalist id={SWITCH_NAMES}>
        <For each={Object.keys(machine.hardware?.switches.by_name ?? {}).sort()}>{(name) => <option value={name} />}</For>
      </datalist>
      <datalist id={DRIVER_NAMES}>
        <For each={Object.keys(machine.hardware?.drivers.by_name ?? {}).sort()}>{(name) => <option value={name} />}</For>
      </datalist>
      <datalist id={EVENT_NAMES}>
        <For each={seenEvents()}>{(name) => <option value={name} />}</For>
      </datalist>
    </div>
  )
}

/** The events in the log, by short name, to offer for a wait */
function seenEvents(): string[] {
  const names = new Set<string>()
  for (const record of machine.log) {
    if ('Event' in record.event) names.add(shortName(record.event.Event.type_name))
  }
  return [...names].sort()
}

function MacroList(props: { open: (draft: Draft) => void }) {
  const [recordDrivers, setRecordDrivers] = createSignal(false)
  const status = () => machine.macros

  const finishRecording = () => {
    const steps = stopRecording()
    props.open({ savedAs: null, title: untitled('recording'), definition: { steps } })
  }

  return (
    <>
      <section class="macros-section">
        <PlayerStatus />
      </section>

      <section class="macros-section">
        <div class="macros-actions">
          <button
            type="button"
            class="macros-button"
            onClick={() => props.open({ savedAs: null, title: untitled('macro'), definition: { steps: [] } })}
          >
            <Plus size={14} /> New
          </button>
          <Show
            when={recording() === null}
            fallback={
              <button type="button" class="macros-button recording" onClick={finishRecording}>
                <Square size={14} /> Stop recording
              </button>
            }
          >
            <button type="button" class="macros-button" onClick={() => startRecording(recordDrivers())}>
              <CircleDot size={14} /> Record
            </button>
            <label class="macros-toggle small">
              <input type="checkbox" checked={recordDrivers()} onChange={(e) => setRecordDrivers(e.currentTarget.checked)} />
              Wait for drivers
            </label>
          </Show>
        </div>
        <Show when={recording() !== null}>
          <p class="macros-note">Recording switches as the machine sees them, from a ball or from clicks in the 3D view.</p>
        </Show>
      </section>

      <section class="macros-section">
        <h2 class="pane-title">Macros</h2>
        <Show when={!macrosFailed()} fallback={<p class="empty">The macros couldn't be read from the machine.</p>}>
          <Show when={macros()} fallback={<p class="empty">Reading macros…</p>}>
            {(list) => (
              <Show when={list().length > 0} fallback={<p class="empty">None yet. Make one, or record what the machine does.</p>}>
                <ul class="macros-list">
                  <For each={list()}>
                    {(info) => (
                      <li classList={{ playing: status().playing?.name === info.name }}>
                        <button
                          type="button"
                          class="macros-icon"
                          aria-label={`Play ${macroTitle(info.name)}`}
                          title="Play"
                          disabled={!info.definition}
                          onClick={() => playMacro(info.name)}
                        >
                          <Play size={14} />
                        </button>
                        <button
                          type="button"
                          class="macros-name"
                          disabled={!info.definition}
                          title={info.error ?? 'Edit'}
                          onClick={() =>
                            info.definition &&
                            props.open({ savedAs: info.name, title: macroTitle(info.name), definition: structuredClone(info.definition) })
                          }
                        >
                          {macroTitle(info.name)}
                        </button>
                        <Show when={info.error}>
                          <span class="badge warn">can't read</span>
                        </Show>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            )}
          </Show>
        </Show>
      </section>
    </>
  )
}

/** What's playing and queued, and why the last macro stopped early */
function PlayerStatus() {
  const status = () => machine.macros
  return (
    <div class="macros-status">
      <Show when={status().playing} fallback={<span class="macros-idle">Nothing playing</span>}>
        {(playing) => (
          <div class="macros-playing">
            <span class="dot" />
            <span>
              <strong>{macroTitle(playing().name)}</strong> · step {playing().step + 1} of {playing().steps}
              {/* the macros that step is playing, inside one another */}
              <For each={playing().within}>{(name) => <> › {macroTitle(name)}</>}</For>
              <Show when={playing().waiting}> · waiting</Show>
            </span>
            <button type="button" class="macros-button" onClick={stopMacros}>
              <Square size={12} /> Stop
            </button>
          </div>
        )}
      </Show>
      <Show when={status().queued.length > 0}>
        <p class="macros-note">Then {status().queued.map(macroTitle).join(', ')}</p>
      </Show>
      <Show when={status().stopped}>
        {(stopped) => (
          <p class="macros-error">
            <strong>{macroTitle(stopped().name)}</strong> stopped: {stopped().reason}
          </p>
        )}
      </Show>
    </div>
  )
}

function MacroEditor(props: { draft: Draft; close: () => void }) {
  const [title, setTitle] = createSignal(props.draft.title)
  const [definition, setDefinition] = createStore<Macro>(props.draft.definition)
  const [saved, setSaved] = createSignal(props.draft.savedAs ? JSON.stringify(props.draft.definition) : null)
  const [savedAs, setSavedAs] = createSignal(props.draft.savedAs)
  const [error, setError] = createSignal<string | null>(null)
  const [busy, setBusy] = createSignal(false)
  const changed = () => saved() !== JSON.stringify(definition) || savedAs() !== macroName(title())

  // When each step starts, after its pause, in milliseconds: from the start of the macro, or after a step that takes as
  // long as the machine does, from when it ended
  const startTimes = createMemo(() => {
    let at = 0
    let afterWait = false
    return definition.steps.map((step): StepTime => {
      const start = { ms: at + step.after_ms, afterWait }
      const length = stepLength(step, savedAs() ? [savedAs()!] : [])
      if (length === null) {
        at = 0
        afterWait = true
      } else {
        at = start.ms + length
      }
      return start
    })
  })

  const update = (change: (steps: MacroStep[]) => void) => setDefinition('steps', produce(change))

  /** Moves the step at `from` to sit before the step now at `to`, or after the last at the end of the list */
  function moveStep(from: number, to: number) {
    if (to === from || to === from + 1) return
    update((steps) => {
      const [moved] = steps.splice(from, 1)
      steps.splice(to > from ? to - 1 : to, 0, moved)
    })
  }

  // A step dragged by its grip: where it's from, and where it would go, as `moveStep` takes it
  let stepList!: HTMLOListElement
  const [drag, setDrag] = createSignal<{ from: number; to: number } | null>(null)
  // where the line showing the drop goes, or `null` where dropping leaves it where it is
  const dropAt = () => {
    const at = drag()
    return at && at.to !== at.from && at.to !== at.from + 1 ? at.to : null
  }

  function startDrag(e: PointerEvent, from: number) {
    if (e.button !== 0) return
    e.preventDefault()
    cancelPicking()
    const grip = e.currentTarget as HTMLElement
    grip.setPointerCapture(e.pointerId)
    setDrag({ from, to: from })
    const move = (event: PointerEvent) => setDrag({ from, to: dropIndex(event.clientY) })
    const end = (event: PointerEvent) => {
      grip.removeEventListener('pointermove', move)
      grip.removeEventListener('pointerup', end)
      grip.removeEventListener('pointercancel', end)
      const at = drag()
      setDrag(null)
      if (at && event.type === 'pointerup') moveStep(at.from, at.to)
    }
    grip.addEventListener('pointermove', move)
    grip.addEventListener('pointerup', end)
    grip.addEventListener('pointercancel', end)
  }

  /** Where a step dropped at `y` goes: before the first step whose middle is below it, or else at the end */
  function dropIndex(y: number): number {
    const rows = [...stepList.children] as HTMLElement[]
    const before = rows.findIndex((row) => {
      const box = row.getBoundingClientRect()
      return y < box.top + box.height / 2
    })
    return before === -1 ? rows.length : before
  }

  async function save() {
    const name = macroName(title())
    if (!title().trim()) return setError('Give it a name first.')
    setBusy(true)
    setError(null)
    try {
      const plain = unwrap(definition)
      await saveMacro(name, plain)
      // a rename is a save by the new name, then letting go of the old
      const previous = savedAs()
      if (previous && previous !== name) await deleteMacro(previous)
      setSavedAs(name)
      setSaved(JSON.stringify(plain))
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  async function remove() {
    const name = savedAs()
    if (!name || !confirm(`Delete ${macroTitle(name)}? Its file is removed from the content folder.`)) return
    try {
      await deleteMacro(name)
      props.close()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  function close() {
    if (changed() && !confirm('Leave without saving your changes?')) return
    cancelPicking()
    props.close()
  }

  return (
    <div class="macro-editor">
      <div class="macros-actions">
        <button type="button" class="macros-button" onClick={close}>
          <ChevronLeft size={14} /> Macros
        </button>
      </div>

      <label class="macros-field">
        <span>Name</span>
        <input type="text" value={title()} spellcheck={false} onInput={(e) => setTitle(e.currentTarget.value)} />
      </label>
      <p class="macros-note mono">{macroName(title())}</p>

      <h2 class="pane-title">Steps</h2>
      <Show when={definition.steps.length > 0} fallback={<p class="empty">No steps yet.</p>}>
        <ol class="macro-steps" ref={stepList}>
          <Index each={definition.steps}>
            {(step, index) => (
              <StepRow
                step={step()}
                index={index}
                last={index === definition.steps.length - 1}
                startsAt={startTimes()[index]}
                editing={savedAs()}
                dragging={drag()?.from === index}
                dropBefore={dropAt() === index}
                dropAfter={dropAt() === definition.steps.length && index === definition.steps.length - 1}
                set={(next) => setDefinition('steps', index, next)}
                grab={(e) => startDrag(e, index)}
                move={(to) => moveStep(index, to)}
                remove={() => update((steps) => void steps.splice(index, 1))}
              />
            )}
          </Index>
        </ol>
      </Show>
      <div class="macros-actions">
        <Menu.Root
          positioning={{ placement: 'bottom-start' }}
          onSelect={(details) => {
            const kind = details.value as ActionKind
            // a new step on a switch or driver goes straight to choosing it in the 3D view
            if (kind === 'Hit' || kind === 'Close' || kind === 'Open' || kind === 'WaitForDriver') pickOnMount = definition.steps.length
            update((steps) => void steps.push({ after_ms: 0, action: newAction(kind) }))
          }}
        >
          <Menu.Trigger class="macros-button">
            <Plus size={14} /> Step
          </Menu.Trigger>
          <Portal>
            <Menu.Positioner>
              <Menu.Content class="macros-menu">
                <For each={ACTIONS}>
                  {(action, index) => (
                    <>
                      {/* each group is set apart from the one before */}
                      <Show when={index() > 0 && ACTIONS[index() - 1].group !== action.group}>
                        <Menu.Separator />
                      </Show>
                      <Menu.Item value={action.kind} class="macros-menu-item">
                        <action.icon size={14} aria-hidden="true" />
                        <Menu.ItemText>{action.label}</Menu.ItemText>
                      </Menu.Item>
                    </>
                  )}
                </For>
              </Menu.Content>
            </Menu.Positioner>
          </Portal>
        </Menu.Root>
      </div>

      <div class="macros-actions macro-editor-footer">
        <button type="button" class="macros-button primary" disabled={busy() || !changed()} onClick={save}>
          Save
        </button>
        <button
          type="button"
          class="macros-button"
          disabled={!savedAs() || changed()}
          title={changed() ? 'Save it to play it' : 'Play'}
          onClick={() => savedAs() && playMacro(savedAs()!)}
        >
          <Play size={14} /> Play
        </button>
        <Show when={savedAs()}>
          <button type="button" class="macros-button danger" onClick={remove}>
            <Trash size={14} /> Delete
          </button>
        </Show>
      </div>
      <Show when={error()}>{(message) => <p class="macros-error">{message()}</p>}</Show>
    </div>
  )
}

function StepRow(props: {
  step: MacroStep
  index: number
  last: boolean
  startsAt: StepTime
  /** The name of the macro it's a step of, which it can't play, or `null` for one not saved yet */
  editing: string | null
  /** Whether it's being dragged to another place */
  dragging: boolean
  /** Whether a dragged step would be dropped just before it, or just after it */
  dropBefore: boolean
  dropAfter: boolean
  set: (step: MacroStep) => void
  /** Its grip was pressed, starting a drag */
  grab: (e: PointerEvent) => void
  /** Moves it before the step now at `to`, as `moveStep` does */
  move: (to: number) => void
  remove: () => void
}) {
  const kind = () => Object.keys(props.step.action)[0] as ActionKind
  const fields = () => Object.values(props.step.action)[0] as Record<string, string | number>
  const setAction = (action: MacroAction) => props.set({ ...props.step, action })
  const setField = (field: string, value: string | number) =>
    setAction({ [kind()]: { ...fields(), [field]: value } } as MacroAction)
  const action = () => ACTIONS.find((a) => a.kind === kind())!
  /** The hardware the step names, which can be chosen in the 3D view, if it names any */
  const hardwareKind = (): PickedKind | null => ('switch' in fields() ? 'switch' : 'driver' in fields() ? 'driver' : null)
  const picking = createMemo(() => pickingHardware() !== null && pickingFor === props.index)

  function pick() {
    const kind = hardwareKind()
    if (!kind || picking()) return cancelPicking()
    pickingFor = props.index
    pickHardware(kind, (id) => {
      const found = kind === 'switch' ? machine.hardware?.switches.by_id[id] : machine.hardware?.drivers.by_id[id]
      if (found) setField(kind, found.name)
    })
  }

  onMount(() => {
    if (pickOnMount !== props.index) return
    pickOnMount = null
    pick()
  })

  return (
    <li
      class="macro-step-row"
      classList={{ dragging: props.dragging, 'drop-before': props.dropBefore, 'drop-after': props.dropAfter }}
    >
      {/* its place on the timeline down the side of the steps */}
      <span
        class="macro-step-when mono"
        title={
          props.startsAt.afterWait
            ? 'When it starts, after the last wait before it ends'
            : 'When it starts, from the start of the macro'
        }
      >
        {(props.startsAt.afterWait ? '+' : '') + formatMs(props.startsAt.ms)}
      </span>
      <div class="macro-step">
      {/* dragged to reorder; the arrow keys move it too */}
      <button
        type="button"
        class="macro-step-grip"
        aria-label="Drag to reorder, or use the up and down arrow keys"
        title="Drag to reorder"
        onPointerDown={(e) => props.grab(e)}
        onKeyDown={(e) => {
          if (e.key === 'ArrowUp' && props.index > 0) props.move(props.index - 1)
          else if (e.key === 'ArrowDown' && !props.last) props.move(props.index + 2)
          else return
          e.preventDefault()
        }}
      >
        <GripVertical size={14} />
      </button>
      <div class="macro-step-main">
      <div class="macro-step-head">
        <span class="macro-step-kind" classList={{ [action().group]: true }}>
          {(() => {
            const Icon = action().icon
            return <Icon size={14} aria-hidden="true" />
          })()}
          {action().label}
        </span>
        <button type="button" class="macros-icon" aria-label="Remove step" title="Remove step" onClick={props.remove}>
          <X size={14} />
        </button>
      </div>
      <div class="macro-step-body">
        <label class="macro-step-number">
          after
          <NumberInput value={props.step.after_ms} set={(after_ms) => props.set({ ...props.step, after_ms })} />
          ms
        </label>
        <Show when={hardwareKind()}>
          {(hardware) => (
            <span class="macro-step-target">
              <input
                type="text"
                list={hardware() === 'switch' ? SWITCH_NAMES : DRIVER_NAMES}
                placeholder={hardware() === 'switch' ? 'Switch' : 'Driver'}
                spellcheck={false}
                classList={{ unknown: !isKnown(hardware() === 'switch' ? 'switches' : 'drivers', String(fields()[hardware()])) }}
                value={String(fields()[hardware()])}
                onChange={(e) => setField(hardware(), e.currentTarget.value)}
              />
              <button
                type="button"
                class="macros-icon"
                classList={{ active: picking() }}
                aria-label={`Choose the ${hardware()} in the 3D view`}
                title={`Choose the ${hardware()} in the 3D view`}
                onClick={pick}
              >
                <Crosshair size={14} />
              </button>
            </span>
          )}
        </Show>
        <Show when={kind() === 'Hit'}>
          <label class="macro-step-number">
            hold
            <NumberInput value={Number(fields().hold_ms)} set={(ms) => setField('hold_ms', ms)} />
            ms
          </label>
        </Show>
        <Show when={kind() === 'WaitForEvent'}>
          <input
            type="text"
            class="macro-step-target"
            list={EVENT_NAMES}
            placeholder="Event, such as BallSaved"
            spellcheck={false}
            value={String(fields().event)}
            onChange={(e) => setField('event', e.currentTarget.value.trim())}
          />
        </Show>
        <Show when={kind() === 'PlayMacro'}>
          <select
            class="macro-step-target"
            classList={{ unknown: !!fields().name && !macros()?.some((info) => info.name === fields().name) }}
            value={String(fields().name)}
            onChange={(e) => setField('name', e.currentTarget.value)}
            aria-label="Macro"
          >
            <option value="" disabled>
              Choose a macro
            </option>
            {/* one it names that's gone, such as after a rename, is still shown so it can be seen what it was */}
            <Show when={fields().name && !macros()?.some((info) => info.name === fields().name)}>
              <option value={String(fields().name)}>{macroTitle(String(fields().name))} (missing)</option>
            </Show>
            <For each={(macros() ?? []).filter((info) => info.name !== props.editing)}>
              {(info) => <option value={info.name}>{macroTitle(info.name)}</option>}
            </For>
          </select>
        </Show>
        <Show when={'timeout_ms' in fields()}>
          <label class="macro-step-number">
            up to
            <NumberInput value={Number(fields().timeout_ms)} set={(ms) => setField('timeout_ms', ms)} />
            ms
          </label>
        </Show>
      </div>
      </div>
      </div>
    </li>
  )
}

/** An action of this kind with nothing chosen yet */
function newAction(kind: ActionKind): MacroAction {
  switch (kind) {
    case 'Hit':
      return { Hit: { switch: '', hold_ms: DEFAULT_HOLD_MS } }
    case 'Close':
      return { Close: { switch: '' } }
    case 'Open':
      return { Open: { switch: '' } }
    case 'WaitForEvent':
      return { WaitForEvent: { event: '', timeout_ms: DEFAULT_TIMEOUT_MS } }
    case 'WaitForDriver':
      return { WaitForDriver: { driver: '', timeout_ms: DEFAULT_TIMEOUT_MS } }
    case 'PlayMacro':
      return { PlayMacro: { name: '' } }
  }
}

// the step choosing a switch in the 3D view, as only one can at a time
let pickingFor: number | null = null
// the step just added that starts choosing its switch once it's shown
let pickOnMount: number | null = null

function NumberInput(props: { value: number; set: (value: number) => void }) {
  return (
    <input
      type="number"
      class="macro-step-ms"
      min={0}
      step={10}
      value={props.value}
      onChange={(e) => props.set(Math.max(0, Math.round(Number(e.currentTarget.value) || 0)))}
    />
  )
}

/** Whether the machine has hardware by this name. An empty name isn't flagged, as it's still to be filled in. */
function isKnown(kind: 'switches' | 'drivers', name: string): boolean {
  const hardware = machine.hardware
  return !name || !hardware || name in hardware[kind].by_name
}

/** `1.25 s`, or `340 ms` under a second */
function formatMs(ms: number): string {
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2).replace(/\.?0+$/, '')} s`
}

/** A name for something new that isn't taken: `macro`, then `macro 2`, and so on */
function untitled(base: string): string {
  const taken = new Set((macros() ?? []).map((info) => macroTitle(info.name)))
  if (!taken.has(base)) return base
  let n = 2
  while (taken.has(`${base} ${n}`)) n++
  return `${base} ${n}`
}
