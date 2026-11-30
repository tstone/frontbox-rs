import { createSignal } from 'solid-js'

/** What can be chosen by clicking it in the 3D view */
export type PickedKind = 'switch' | 'driver'

// While set, the next click on hardware of this kind in the 3D view chooses it for `chosen`, rather than pressing it
const [picker, setPicker] = createSignal<{ kind: PickedKind; chosen: (id: number) => void } | null>(null)

/** The kind of hardware being chosen by clicking it in the 3D view, or `null` while none is */
export const picking = (): PickedKind | null => picker()?.kind ?? null

/** Has the next click on a switch or driver in the 3D view choose it for `chosen`, by its id */
export function pickHardware(kind: PickedKind, chosen: (id: number) => void) {
  setPicker({ kind, chosen })
}

export function cancelPicking() {
  setPicker(null)
}

/** Gives clicked hardware to what's choosing hardware of its kind. Returns whether something was. */
export function takePicked(kind: PickedKind, id: number): boolean {
  const current = picker()
  if (current?.kind !== kind) return false
  setPicker(null)
  current.chosen(id)
  return true
}
