import { createSignal } from 'solid-js'
import type { Macro } from '../types/generated/Macro'
import type { MacroInfo } from '../types/generated/MacroInfo'
import type { MacroStep } from '../types/generated/MacroStep'
import type { TraceRecord } from '../types/generated/TraceRecord'
import { machine, onTrace, sendToMachine } from './console'

const [list, setList] = createSignal<MacroInfo[] | null>(null)
const [listFailed, setListFailed] = createSignal(false)

/** Every macro in the content folder, by name. `null` until they're first read. */
export const macros = list
export const macrosFailed = listFailed

/** Reads every macro again, as files can change on the machine at any time */
export async function refreshMacros() {
  try {
    const response = await fetch('/content/macros')
    if (!response.ok) throw new Error(response.statusText)
    setList(await response.json())
    setListFailed(false)
  } catch {
    setListFailed(true)
  }
}

/** Writes a macro to the content folder, replacing any by that name. Rejects with the machine's reason. */
export async function saveMacro(name: string, definition: Macro) {
  const response = await fetch(macroUrl(name), {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(definition),
  })
  if (!response.ok) throw new Error((await response.text()) || response.statusText)
  await refreshMacros()
}

/** Removes a macro from the content folder. Rejects with the machine's reason. */
export async function deleteMacro(name: string) {
  const response = await fetch(macroUrl(name), { method: 'DELETE' })
  if (!response.ok) throw new Error((await response.text()) || response.statusText)
  await refreshMacros()
}

const macroUrl = (name: string) => `/content/macros/${name.split('/').map(encodeURIComponent).join('/')}`

/** Where a macro by this title is kept in the content folder: `plunge` is `macros/plunge.macro` */
export const macroName = (title: string) => `macros/${title.trim()}.macro`

/** What a macro is called, without its folder and extension: `macros/plunge.macro` is `plunge` */
export const macroTitle = (name: string) => name.replace(/^macros\//, '').replace(/\.macro$/, '')

export const playMacro = (name: string) => sendToMachine({ type: 'PlayMacro', name })
export const stopMacros = () => sendToMachine({ type: 'StopMacros' })

/** How long a switch can be away from its initial state and still be recorded as a hit, rather than two steps */
const LONGEST_HIT_MS = 1000
/** How long a recorded wait for a driver waits before the macro gives up */
const RECORDED_TIMEOUT_MS = 5000

/** Something recorded, at a time in milliseconds on the machine's clock (`TraceRecord::at_ms`) */
type Recorded = { at: number } & ({ switch: string; closed: boolean } | { driver: string })

const [recordingSince, setRecordingSince] = createSignal<number | null>(null)
let recorded: Recorded[] = []
let recordDrivers = false
let stopListening: (() => void) | null = null

/** When recording started, by the browser's clock, or `null` while not recording */
export const recording = recordingSince

/**
 * Records the switch changes the machine sees, whether from a ball or from clicks in the console, to make a macro of.
 * With `drivers`, each driver the app fires is recorded too, as a wait for it, so the steps after it keep in time with
 * the machine rather than with the clock.
 */
export function startRecording(drivers: boolean) {
  stopListening?.()
  recorded = []
  recordDrivers = drivers
  setRecordingSince(Date.now())
  stopListening = onTrace(record)
}

/** Stops recording, with what was recorded as a macro's steps */
export function stopRecording(): MacroStep[] {
  stopListening?.()
  stopListening = null
  setRecordingSince(null)
  return recordedSteps(recorded)
}

function record(trace: TraceRecord) {
  const event = trace.event
  const hardware = machine.hardware
  if (!hardware) return
  if ('SwitchStateChange' in event) {
    const { switch_id, state } = event.SwitchStateChange
    const name = hardware.switches.by_id[switch_id]?.name
    if (name) recorded.push({ at: trace.at_ms, switch: name, closed: state === 'Closed' })
  } else if (recordDrivers && 'DriverStateChange' in event && event.DriverStateChange.state !== 'Off') {
    const name = hardware.drivers.by_id[event.DriverStateChange.driver_id]?.name
    if (name) recorded.push({ at: trace.at_ms, driver: name })
  }
}

/**
 * Steps that do what was recorded, in time. A switch that goes away from its initial state and comes back soon after
 * is one hit. The first step comes straight away, however long the recording ran before it.
 */
export function recordedSteps(entries: Recorded[]): MacroStep[] {
  const steps: { at: number; step: MacroStep }[] = []
  const used = new Set<number>()
  entries.forEach((entry, index) => {
    if (used.has(index)) return
    if ('driver' in entry) {
      steps.push({ at: entry.at, step: step(0, { WaitForDriver: { driver: entry.driver, timeout_ms: RECORDED_TIMEOUT_MS } }) })
      return
    }
    const away = entry.closed !== initiallyClosed(entry.switch)
    const back = away
      ? entries.findIndex(
          (other, at) => at > index && 'switch' in other && other.switch === entry.switch && other.closed !== entry.closed,
        )
      : -1
    if (back !== -1 && entries[back].at - entry.at <= LONGEST_HIT_MS) {
      used.add(back)
      steps.push({ at: entry.at, step: step(0, { Hit: { switch: entry.switch, hold_ms: entries[back].at - entry.at } }) })
      return
    }
    const action = entry.closed ? { Close: { switch: entry.switch } } : { Open: { switch: entry.switch } }
    steps.push({ at: entry.at, step: step(0, action) })
  })
  // each step's pause is from when the one before it ended, which for a hit is once it lets go
  let ended: number | null = null
  for (const { at, step } of steps) {
    step.after_ms = ended === null ? 0 : Math.max(0, at - ended)
    ended = at + ('Hit' in step.action ? step.action.Hit.hold_ms : 0)
  }
  return steps.map(({ step }) => step)
}

const step = (after_ms: number, action: MacroStep['action']): MacroStep => ({ after_ms, action })

function initiallyClosed(name: string): boolean {
  const id = machine.hardware?.switches.by_name[name]?.id
  return id !== undefined && machine.hardware?.switches.initial_states[id] === 'Closed'
}

/**
 * How long a step takes once its pause is over, in milliseconds. `null` for one that takes as long as the machine does:
 * a wait, or playing a macro with one, or a macro that's missing or already among `playing`, the macros it's inside.
 */
export function stepLength(step: MacroStep, playing: string[]): number | null {
  const action = step.action
  if ('Hit' in action) return action.Hit.hold_ms
  if ('WaitForEvent' in action || 'WaitForDriver' in action) return null
  if (!('PlayMacro' in action)) return 0
  const name = action.PlayMacro.name
  const steps = macros()?.find((info) => info.name === name)?.definition?.steps
  if (!steps || playing.includes(name)) return null
  let total = 0
  for (const inner of steps) {
    const length = stepLength(inner, [...playing, name])
    if (length === null) return null
    total += inner.after_ms + length
  }
  return total
}
