import { systemName } from '../state/console'

/** A system's name, linking to it in the Systems tab */
export default function SystemLink(props: { id: number }) {
  return (
    <a
      class="system-link"
      href={`#systems/${props.id}`}
      title={`System #${props.id}`}
      // a link in a row that opens on a click shouldn't open it too
      onClick={(e) => e.stopPropagation()}
    >
      {systemName(props.id)}
    </a>
  )
}
