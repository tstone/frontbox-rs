import type { PreviewTrack } from '../types/generated/PreviewTrack'
import type { SceneSource } from '../types/generated/SceneSource'
import { machine, sendToMachine } from './console'

/** The operator config that turns the machine's editor preview on and off, as `EDITOR_PREVIEW` in `src/editor_preview.rs` */
const CONFIG = 'editor_preview'
/** The `MachineProgram` slot, which the console lists with the states: who holds it, or nothing */
const PROGRAM_SLOT = 'frontbox_core::systems::slot::MachineProgram'
/** The system holding the slot while the preview is on */
const PREVIEW_SYSTEM = 'frontbox_console::editor_preview::EditorPreviewSystem'

/** Whether the app can show the scene editor's preview on the machine itself: it has an `EditorPreviewSystem` */
export const machinePreviewAvailable = () => CONFIG in machine.configs

/** Whether the machine is showing what the scene editor sends it */
export function machinePreviewRunning() {
  const holder = machine.states[PROGRAM_SLOT] as { name: string } | null | undefined
  return holder?.name === PREVIEW_SYSTEM
}

/** Turns the machine's editor preview on or off. It only comes on while the machine has nothing else running. */
export function setMachinePreview(on: boolean) {
  sendToMachine({ type: 'SetConfig', key: CONFIG, value: { Bool: on } })
}

type Moment = { source: SceneSource; time: number; cycle: number | null; seed: number; playing: boolean; music: PreviewTrack | null }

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
