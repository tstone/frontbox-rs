import { createSignal } from 'solid-js'
import type { PaletteList } from '../types/generated/PaletteList'
import { NAMED_COLORS } from '../types/generated/namedColors'
import { machine } from './console'

export type Rgb = [number, number, number]

const [list, setList] = createSignal<PaletteList | null>(null)
const [listFailed, setListFailed] = createSignal(false)

/** Every palette the machine has: the game's, those in its content folder, and those frontbox comes with */
export const palettes = list
export const palettesFailed = listFailed

/** Reads every palette again, as files can change on the machine at any time */
export async function refreshPalettes() {
  try {
    const response = await fetch('/content/palettes')
    if (!response.ok) throw new Error(response.statusText)
    setList(await response.json())
    setListFailed(false)
  } catch {
    setListFailed(true)
  }
}

/** The game's palette as `#rrggbb`, or `null` for a game without one */
export function gamePalette(): string[] | null {
  const all = list()
  const game = all?.palettes.find((palette) => palette.name === all.game)
  return game && game.colors.length > 0 ? game.colors.map((hex) => `#${hex}`) : null
}

/** What a color picker offers: the game's palette, or the named colors for a game without one */
export function pickerSwatches(): { name: string; hex: string }[] {
  return gamePalette()?.map((hex) => ({ name: hex, hex })) ?? NAMED_COLORS.map(({ name, hex }) => ({ name, hex }))
}

/** Writes a palette to the content folder, replacing any by that name. Rejects with the machine's reason. */
export async function savePalette(name: string, colors: Rgb[]) {
  const response = await fetch(paletteUrl(name), { method: 'PUT', body: paletteFile(colors) })
  if (!response.ok) throw new Error((await response.text()) || response.statusText)
  await refreshPalettes()
}

/** Removes a palette from the content folder. Rejects with the machine's reason. */
export async function deletePalette(name: string) {
  const response = await fetch(paletteUrl(name), { method: 'DELETE' })
  if (!response.ok) throw new Error((await response.text()) || response.statusText)
  await refreshPalettes()
}

const paletteUrl = (name: string) => `/content/palettes/${name.split('/').map(encodeURIComponent).join('/')}`

/** A palette's file: one `rrggbb` line per color, as Lospec's `.hex` downloads are */
export function paletteFile(colors: Rgb[]): string {
  return colors.map((rgb) => toHex(rgb).slice(1) + '\n').join('')
}

/**
 * The colors in a `.hex` file's text, or in anything pasted that lists colors as hex: with or without `#`, one or many
 * to a line. `null` when it has none.
 */
export function parsePalette(text: string): Rgb[] | null {
  const colors = [...text.matchAll(/#?\b([0-9a-f]{6})\b/gi)].map((match) => fromHex(match[1]))
  return colors.length > 0 ? colors : null
}

export const fromHex = (hex: string): Rgb => {
  const digits = hex.replace('#', '')
  return [0, 2, 4].map((at) => parseInt(digits.slice(at, at + 2), 16)) as Rgb
}

export const toHex = (rgb: Rgb) => '#' + rgb.map((channel) => channel.toString(16).padStart(2, '0')).join('')

/**
 * Groups of entries the DMD shows as the same color: those that come out at the same 6-bit levels after its correction,
 * with dithering off. Empty while the machine has no DMD correction.
 */
export function dmdTwins(colors: Rgb[]): number[][] {
  const correction = dmdCorrection()
  if (!correction) return []
  const byLevels = new Map<string, number[]>()
  colors.forEach((rgb, index) => {
    const key = rgb.map((value, channel) => sixBit(correction, channel, value)).join(',')
    byLevels.set(key, [...(byLevels.get(key) ?? []), index])
  })
  return [...byLevels.values()].filter((group) => group.length > 1)
}

/** `ColorCorrectionValues` in `frontbox-core/src/hardware/color_correction.rs` */
type Correction = { gamma: number; linearSegment: number; minimum: number; gains: Rgb; level: number }

/** The DMD's correction as the machine has it set, by `DMD_CORRECTION`'s configs in `frontbox-dmd/src/pin2dmd.rs` */
function dmdCorrection(): Correction | null {
  const value = (label: string) => {
    const config = machine.configs[`DMD ${label}`]
    return config && 'Int' in config.value ? config.value.Int : null
  }
  const gamma = value('Gamma')
  if (gamma === null) return null
  const percent = (label: string, otherwise: number) => (value(label) ?? otherwise) / 100
  return {
    gamma: gamma / 100,
    linearSegment: percent('Linear Segment', 0),
    minimum: percent('Minimum', 0),
    gains: [percent('Red Gain', 100), percent('Green Gain', 100), percent('Blue Gain', 100)],
    level: percent('Level', 100),
  }
}

/** A channel's 6-bit level on the `Pin2Dmd`, as its `levels` and `six_bit` round it with dithering off */
function sixBit(correction: Correction, channel: number, value: number): number {
  const input = value / 255
  const end = correction.linearSegment
  const curve = input < end ? input * end ** (correction.gamma - 1) : input ** correction.gamma
  const share = correction.gains[channel] * correction.level * curve
  const corrected = share <= 0 ? 0 : correction.minimum + (1 - correction.minimum) * share
  const sixteenths = Math.round(Math.min(Math.max(corrected, 0), 1) * 63 * 16)
  return Math.min(Math.floor((sixteenths + 8) / 16), 63)
}
