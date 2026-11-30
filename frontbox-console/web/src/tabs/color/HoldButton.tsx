import { createSignal, onCleanup, type JSX } from 'solid-js'
import './HoldButton.css'

/**
 * A button that does something while it's held down, by pointer or the space bar, and undoes it when let go or
 * removed from the page. It's as wide as its wider label, so it stays under the finger when the label changes.
 */
export function HoldButton(props: {
  onPress: () => void
  onRelease: () => void
  disabled?: boolean
  title?: string
  children: (held: boolean) => JSX.Element
}) {
  const [held, setHeld] = createSignal(false)
  const press = () => {
    if (held() || props.disabled) return
    setHeld(true)
    props.onPress()
  }
  const release = () => {
    if (!held()) return
    setHeld(false)
    props.onRelease()
  }
  onCleanup(release)

  return (
    <button
      type="button"
      class="compare"
      classList={{ active: held() }}
      disabled={props.disabled && !held()}
      title={props.title}
      onPointerDown={(e) => {
        // a finger that drifts off the button while held doesn't let go of it
        e.currentTarget.setPointerCapture(e.pointerId)
        press()
      }}
      onPointerUp={release}
      onPointerCancel={release}
      onLostPointerCapture={release}
      // a long press on a phone would otherwise open a menu
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => e.key === ' ' && !e.repeat && press()}
      onKeyUp={(e) => e.key === ' ' && release()}
    >
      <span class="hold-labels">
        <span classList={{ hidden: held() }} aria-hidden={held()}>{props.children(false)}</span>
        <span classList={{ hidden: !held() }} aria-hidden={!held()}>
          {props.children(true)}
        </span>
      </span>
    </button>
  )
}
