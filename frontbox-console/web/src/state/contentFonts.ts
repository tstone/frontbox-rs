import { createSignal } from 'solid-js'
import type { FontInfo } from '../types/generated/FontInfo'

const [fonts, setFonts] = createSignal<FontInfo[]>([])

/** Every font a scene can use, by the name a scene uses for it, from the smallest capitals to the largest */
export const contentFonts = () => fonts().map(({ name }) => name)

/** For a pixel font, the size that's one scene unit to its pixels, which it's crisp at whole multiples of */
export const fontPixelSize = (name: string) => fonts().find((font) => font.name === name)?.pixel_size ?? undefined

/** Where a font came from, if that's known: its page, who made it, and its license */
export const fontCredit = (name: string) => fonts().find((font) => font.name === name)?.credit ?? undefined

/**
 * Adds a font from the BitFontMaker2 gallery to the content folder, by its id or the link to its page, giving back its
 * name. The machine fetches it, as the gallery doesn't let the console's page. Throws what to show if it can't.
 */
export async function addFontFromGallery(typed: string): Promise<string> {
  const response = await fetch('/content/font-gallery', { method: 'POST', body: typed })
  const text = await response.text()
  if (!response.ok) throw new Error(text || "The font couldn't be added")
  await refreshContentFonts()
  return text
}

/** The tallest a preview's capitals are drawn, in CSS pixels */
const PREVIEW_CAP_HEIGHT = 16

/**
 * The CSS font size a font is previewed at. A pixel font is drawn at the largest whole multiple of its pixel size that
 * keeps its capitals at most `capHeight` CSS pixels, so its pixels stay square, or scaled down past that for a large one.
 * Any other font is drawn at 1.125rem, scaled as `capHeight` is.
 */
export function fontPreviewSize(name: string, capHeight = PREVIEW_CAP_HEIGHT): string {
  const font = fonts().find((each) => each.name === name)
  if (font?.pixel_size == null || font.cap_height == null) return `${(1.125 * capHeight) / PREVIEW_CAP_HEIGHT}rem`
  const multiple = Math.floor(capHeight / font.cap_height)
  return multiple >= 1 ? `${font.pixel_size * multiple}px` : `${(font.pixel_size * capHeight) / font.cap_height}px`
}

/** The CSS font families a font has been loaded into the page under, by its name */
const families = new Map<string, string>()

/** The CSS font family to show text in a font, loading its file from the machine the first time it's asked for */
export function fontFamily(name: string): string {
  let family = families.get(name)
  if (family === undefined) {
    family = `content-font-${families.size}`
    families.set(name, family)
    const face = new FontFace(family, `url(/content/fonts/${name.split('/').map(encodeURIComponent).join('/')})`)
    document.fonts.add(face)
    // one that can't be read shows in the fallback font
    face.load().catch(() => {})
  }
  return family
}

/** The folder the fonts frontbox comes with are named under, as `frontbox/fonts/TinyPix.ttf` */
const BUNDLED = 'frontbox/'

/** Which fonts a font is listed with: the game's own, or the ones frontbox comes with */
export const fontGroup = (name: string) => (name.startsWith(BUNDLED) ? 'Frontbox' : 'Game')

/**
 * A font's name, and for a pixel font how many pixels tall its capitals are, as "TinyPix (4)". One frontbox comes
 * with goes by its file's stem, as they're all in one folder. The game's own keeps its path, which may be what tells
 * two apart.
 */
export function fontLabel(name: string) {
  const capHeight = fonts().find((font) => font.name === name)?.cap_height
  const shown = name.startsWith(BUNDLED) ? name.slice(name.lastIndexOf('/') + 1).replace(/\.[^.]+$/, '') : name
  return capHeight == null ? shown : `${shown} (${capHeight})`
}

/** Scans the folder, which can change on the machine at any time */
export async function refreshContentFonts() {
  try {
    const response = await fetch('/content/fonts')
    if (!response.ok) throw new Error(response.statusText)
    setFonts(sortedBySize(await response.json()))
  } catch {
    // a font field still shows the one it has, and can be typed into
  }
}

/** Pixel fonts from the smallest capitals to the largest, then the rest, each by name */
function sortedBySize(fonts: FontInfo[]) {
  const size = (font: FontInfo) => font.cap_height ?? Infinity
  return [...fonts].sort((a, b) => size(a) - size(b) || a.name.localeCompare(b.name))
}
