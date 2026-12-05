import { Dialog } from '@ark-ui/solid/dialog'
import { createEffect, createSignal, For, on, Show } from 'solid-js'
import { Portal } from 'solid-js/web'
import { likelyBpm, round } from '../../lib/tempo'
import { addResourceFile, analyzeTrack, readAnalysis, readTrack, saveTrack } from '../../state/resources'

/** The folder of the content folder each kind is added to by default, and the one music has to be in */
const ROOT: Record<'sounds' | 'music', string> = { sounds: 'sounds', music: 'music' }

/** The files a sound or a track can be, as the machine plays them */
const ACCEPT = '.wav,.mp3,.ogg,.flac'

/** The folder choice for a new one, typed in */
const NEW_FOLDER = '\u0000new'

/**
 * Adds sounds or music tracks from this computer to the machine's content folder, into a folder already there or a new
 * one. Each track is analyzed once it's added, and its tempo and first beat set from what's detected, as Analyze does.
 * It stays open with what went wrong if any can't be added.
 */
export default function AddFilesDialog(props: {
  kind: 'sounds' | 'music'
  /** The folders already holding some of this kind, by their path in the content folder */
  folders: string[]
  open: boolean
  onClose: () => void
  /** Called with the names of those added, once they all have been, whether or not all of them were */
  onAdded: (names: string[]) => void
}) {
  const [files, setFiles] = createSignal<File[]>([])
  const [folder, setFolder] = createSignal(ROOT[props.kind])
  const [newFolder, setNewFolder] = createSignal('')
  const [working, setWorking] = createSignal<string | null>(null)
  const [errors, setErrors] = createSignal<string[]>([])

  const root = () => ROOT[props.kind]
  const choices = () => [...new Set([root(), ...props.folders])].sort()

  createEffect(
    on(
      () => props.open,
      (open) => {
        if (!open) return
        setFiles([])
        setFolder(root())
        setNewFolder(`${root()}/`)
        setErrors([])
      },
    ),
  )

  /** Where they go, as a path in the content folder */
  const target = () => (folder() === NEW_FOLDER ? newFolder() : folder()).trim().replace(/^\/+|\/+$/g, '')

  const add = async (e: SubmitEvent) => {
    e.preventDefault()
    if (files().length === 0 || working()) return
    setErrors([])
    const added: string[] = []
    const failed: string[] = []
    for (const [index, file] of files().entries()) {
      const name = [target(), file.name].filter(Boolean).join('/')
      const of = files().length > 1 ? ` ${index + 1} of ${files().length}` : ''
      try {
        setWorking(`Adding${of}…`)
        await addResourceFile(props.kind, name, file)
        added.push(name)
        if (props.kind === 'music') {
          setWorking(`Analyzing${of}…`)
          await analyzeAndFill(name)
        }
      } catch (err) {
        failed.push(`${file.name}: ${err instanceof Error ? err.message : String(err)}`)
      }
    }
    setWorking(null)
    setErrors(failed)
    if (added.length > 0) props.onAdded(added)
    if (failed.length === 0) props.onClose()
  }

  return (
    <Dialog.Root lazyMount unmountOnExit open={props.open} onOpenChange={(details) => !details.open && !working() && props.onClose()}>
      <Portal>
        <Dialog.Backdrop class="scene-dialog-backdrop" />
        <Dialog.Positioner class="scene-dialog-positioner">
          <Dialog.Content class="scene-dialog scene-dialog-small">
            <header>
              <Dialog.Title>{props.kind === 'music' ? 'Add music' : 'Add sounds'}</Dialog.Title>
              <Dialog.CloseTrigger aria-label="Close" disabled={working() !== null}>
                ×
              </Dialog.CloseTrigger>
            </header>
            <form class="resource-add" onSubmit={add}>
              <label class="resource-field">
                <span class="resource-field-label">{props.kind === 'music' ? 'Tracks' : 'Sounds'}</span>
                <input type="file" multiple accept={ACCEPT} onChange={(e) => setFiles([...(e.currentTarget.files ?? [])])} />
              </label>
              <label class="resource-field">
                <span class="resource-field-label">Into</span>
                <select value={folder()} onChange={(e) => setFolder(e.currentTarget.value)}>
                  <For each={choices()}>{(choice) => <option value={choice}>{choice}</option>}</For>
                  <option value={NEW_FOLDER}>New folder…</option>
                </select>
              </label>
              <Show when={folder() === NEW_FOLDER}>
                <label class="resource-field">
                  <span class="resource-field-label">New folder</span>
                  <input type="text" spellcheck={false} value={newFolder()} onInput={(e) => setNewFolder(e.currentTarget.value)} />
                </label>
              </Show>
              <p class="resource-hint">
                {props.kind === 'music'
                  ? "Tracks go in the music folder, or a folder in it. Each is analyzed once it's added, and its tempo and first beat set from what's detected."
                  : 'Sounds can go in any folder but music, which is for tracks.'}
              </p>
              <For each={errors()}>{(error) => <p class="resource-error">{error}</p>}</For>
              <footer>
                <Show when={working()}>
                  {(text) => (
                    <span class="resource-hint resource-working">
                      <span class="resource-spinner" aria-hidden="true" />
                      {text()}
                    </span>
                  )}
                </Show>
                <button type="submit" class="scene-button" disabled={files().length === 0 || target() === '' || working() !== null}>
                  {files().length > 1 ? `Add ${files().length}` : 'Add'}
                </button>
              </footer>
            </form>
          </Dialog.Content>
        </Dialog.Positioner>
      </Portal>
    </Dialog.Root>
  )
}

/** Has the machine analyze a track just added, and sets its tempo and first beat from what's detected */
async function analyzeAndFill(name: string) {
  await analyzeTrack(name)
  const [{ track }, analysis] = await Promise.all([readTrack(name), readAnalysis(name)])
  const tempo = analysis?.tempo
  if (!tempo || (track.bpm != null && track.first_beat != null)) return
  await saveTrack(name, { ...track, bpm: track.bpm ?? likelyBpm(tempo.bpm), first_beat: track.first_beat ?? round(tempo.first_beat) })
}
