import { Dialog } from '@ark-ui/solid/dialog'
import { createEffect, createSignal, on, Show } from 'solid-js'
import { Portal } from 'solid-js/web'

/**
 * Asks where a file is to go, as its path in the content folder: another folder moves it, another name renames it, and
 * a folder that isn't there yet is made. It stays open with the error if `onMove` throws, such as the name being taken.
 */
export default function MoveDialog(props: {
  /** The file's path in the content folder, `null` while the dialog is shut */
  name: string | null
  /** What else goes with it, to say so: a track's settings and analysis */
  along?: string
  onClose: () => void
  onMove: (to: string) => Promise<void>
}) {
  const [typed, setTyped] = createSignal('')
  const [error, setError] = createSignal<string | null>(null)
  const [moving, setMoving] = createSignal(false)
  let input: HTMLInputElement | undefined

  createEffect(
    on(
      () => props.name,
      (name) => {
        setTyped(name ?? '')
        setError(null)
        // the name without its folder or extension, which is what's most often changed
        queueMicrotask(() => {
          if (!input || !name) return
          const start = name.lastIndexOf('/') + 1
          const end = name.lastIndexOf('.')
          input.setSelectionRange(start, end > start ? end : name.length)
        })
      },
    ),
  )

  const to = () => typed().trim().replace(/^\/+/, '')

  const submit = async (e: SubmitEvent) => {
    e.preventDefault()
    if (to() === '' || to() === props.name || moving()) return
    setMoving(true)
    setError(null)
    try {
      await props.onMove(to())
      props.onClose()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setMoving(false)
    }
  }

  return (
    <Dialog.Root lazyMount unmountOnExit open={props.name !== null} onOpenChange={(details) => !details.open && props.onClose()} initialFocusEl={() => input ?? null}>
      <Portal>
        <Dialog.Backdrop class="scene-dialog-backdrop" />
        <Dialog.Positioner class="scene-dialog-positioner">
          <Dialog.Content class="scene-dialog scene-dialog-small">
            <header>
              <Dialog.Title>Rename or move</Dialog.Title>
              <Dialog.CloseTrigger aria-label="Close">×</Dialog.CloseTrigger>
            </header>
            <form onSubmit={submit}>
              <input ref={input} type="text" aria-label="Path in the content folder" spellcheck={false} value={typed()} onInput={(e) => setTyped(e.currentTarget.value)} />
              <p class="scene-note">
                Change its name to rename it, or its folder to move it. A folder that isn't there yet is made. It keeps its extension{props.along ? `, and its ${props.along} go with it` : ''}.
              </p>
              <Show when={error()}>{(text) => <p class="scene-note scene-note-warn">{text()}</p>}</Show>
              <footer>
                <button type="submit" class="scene-button" disabled={to() === '' || to() === props.name || moving()}>
                  {moving() ? 'Moving…' : 'Move'}
                </button>
              </footer>
            </form>
          </Dialog.Content>
        </Dialog.Positioner>
      </Portal>
    </Dialog.Root>
  )
}
