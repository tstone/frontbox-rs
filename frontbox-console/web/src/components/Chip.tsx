import type { JSX } from 'solid-js'
import './Chip.css'

/** A small rounded count or tag, as for how many actions something caused */
export default function Chip(props: { children: JSX.Element; title?: string }) {
  return (
    <span class="chip" title={props.title}>
      {props.children}
    </span>
  )
}
