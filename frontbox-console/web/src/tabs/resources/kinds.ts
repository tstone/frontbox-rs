import type { ResourceEntry } from '../../types/generated/ResourceEntry'
import type { ResourceListing } from '../../types/generated/ResourceListing'

/** A kind of resource the tab lists. Generators are shape and image generators together. */
export type Kind = 'scenes' | 'images' | 'fonts' | 'sounds' | 'music' | 'palettes' | 'generators'

/**
 * One item of a kind. `key` tells it apart from every other of its kind, which its name alone doesn't for generators: a
 * shape and an image generator can share a name.
 */
export type Item = ResourceEntry & { key: string; generator?: 'shape' | 'image' }

/** The kinds in the order they're listed, each with what it's called, what one is called, and what it is */
export const KINDS: { kind: Kind; label: string; one: string; about: string }[] = [
  {
    kind: 'scenes',
    label: 'Scenes',
    one: 'scene',
    about: "Layers (text, shapes, images, effects) on one timeline, each drawn on a display or on the playfield's lights. The game plays one by its name, its path in the content folder.",
  },
  { kind: 'images', label: 'Images', one: 'image', about: 'Pictures a scene draws, still or animated.' },
  { kind: 'fonts', label: 'Fonts', one: 'font', about: "Typefaces a scene's text is drawn in." },
  { kind: 'sounds', label: 'Sounds', one: 'sound', about: 'Sound effects and callouts, played by the game or by a scene.' },
  { kind: 'music', label: 'Music', one: 'track', about: "Tracks in the content folder's music folder, each with settings for how it loops and how loud it is." },
  { kind: 'palettes', label: 'Palette', one: 'palette', about: "The game's colors, which a display is drawn in and the color pickers offer." },
  { kind: 'generators', label: 'Generators', one: 'generator', about: "Shapes and images made by the game's code, which a scene names. They're code, so there's nothing to change here." },
]

export const kindInfo = (kind: Kind) => KINDS.find((each) => each.kind === kind)!

/** A kind's items, as the listing has them */
export function itemsOf(listing: ResourceListing, kind: Kind): Item[] {
  if (kind === 'generators') {
    const shapes = listing.shape_generators.map((entry): Item => ({ ...entry, key: `shape:${entry.name}`, generator: 'shape' }))
    const images = listing.image_generators.map((entry): Item => ({ ...entry, key: `image:${entry.name}`, generator: 'image' }))
    return [...shapes, ...images]
  }
  return listing[kind].map((entry) => ({ ...entry, key: entry.name }))
}

/** The kinds that are only files, which the tab can delete. Scenes are files too, with their own editor. */
export type FileKind = 'images' | 'fonts' | 'sounds' | 'music'
export const isFileKind = (kind: Kind): kind is FileKind => kind === 'images' || kind === 'fonts' || kind === 'sounds' || kind === 'music'

/** Whether there's a file to rename or delete, rather than only something code added. One that replaces is a file. */
export const isFile = (item: Item) => item.replaced || (!item.built_in && !item.from_code)

/** Whether an item can be deleted from the tab */
export const deletable = (kind: Kind, item: Item) => isFile(item) && (kind === 'scenes' || isFileKind(kind))

/** What a row's tag says about where an item is from, if anything: a generator is always the app's code */
export function sourceTag(kind: Kind, item: Item): string | null {
  const source = item.built_in ? 'built in' : item.from_code && kind !== 'generators' ? 'from code' : null
  return source && (item.replaced ? `${source}, replaced` : source)
}

/** What an item's tag means, in full */
export function sourceTitle(item: Item): string {
  const source = item.built_in ? 'Comes with frontbox' : "Added by the app's code"
  return item.replaced ? `${source}, and a file in the content folder is used in its place` : source
}
