import type { SceneSource } from '../types/generated/SceneSource'
import { machine, sendToMachine } from './console'

/** The operator config that turns the machine's editor preview on and off, as `EDITOR_PREVIEW` in `src/editor_preview.rs` */
const CONFIG = 'editor_preview'
/** The activity the machine runs while it's on, as `EDITOR_PREVIEW_ACTIVITY` */
const ACTIVITY = 'Editor Preview'
const MACHINE_ACTIVITY = 'frontbox_pinball::coordinator::MachineActivity'

/** Whether the app can show the scene editor's preview on the machine itself: it has an `EditorPreviewSystem` */
export const machinePreviewAvailable = () => CONFIG in machine.configs

/** Whether the machine is showing what the scene editor sends it */
export function machinePreviewRunning() {
  const activity = machine.states[MACHINE_ACTIVITY] as { running?: Record<string, string> | null } | undefined
  return activity?.running?.Utility === ACTIVITY
}

/** Turns the machine's editor preview on or off. It only comes on while the machine has nothing else running. */
export function setMachinePreview(on: boolean) {
  sendToMachine({ type: 'SetConfig', key: CONFIG, value: { Bool: on } })
}

type Moment = { source: SceneSource; time: number; cycle: number | null; seed: number; playing: boolean }

let waiting: Moment | null = null
let frame: number | null = null

/**
 * Has the machine show a moment of a scene, and play on from it if `playing`. Only the newest of a frame is sent, so
 * scrubbing can't queue them up.
 */
export function showOnMachine(moment: Moment) {
  waiting = moment
  frame ??= requestAnimationFrame(() => {
    frame = null
    if (waiting) sendToMachine({ type: 'ShowOnMachine', ...waiting })
    waiting = null
  })
}

/** Takes the scene off the machine */
export function clearMachinePreview() {
  waiting = null
  sendToMachine({ type: 'ClearMachinePreview' })
}
