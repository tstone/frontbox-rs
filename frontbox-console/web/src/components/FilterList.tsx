import { Checkbox } from '@ark-ui/solid/checkbox'
import { createMemo, For, Show, type JSX } from 'solid-js'
import './FilterList.css'

export type FilterOption = {
  value: string
  label: string
  count?: number
  /** CSS color for a leading dot */
  color?: string
}

type Props = {
  title: string
  options: FilterOption[]
  isChecked: (value: string) => boolean
  onChange: (value: string, checked: boolean) => void
  /** Leads an option's label in place of a dot */
  icon?: (value: string) => JSX.Element
}

/**
 * Checkboxes for what to show. Options usually come from counting what's shown, and are made again whenever it
 * changes, so rows are kept by their value rather than by the option: a row stays as it is, with only its count
 * changing, and a click on it isn't lost to it being drawn again under the pointer.
 */
export default function FilterList(props: Props) {
  const setAll = (checked: boolean) => props.options.forEach((o) => props.onChange(o.value, checked))
  const values = createMemo(() => props.options.map((option) => option.value), undefined, {
    equals: (a, b) => a.length === b.length && a.every((value, i) => value === b[i]),
  })

  return (
    <section class="filter-list">
      <header>
        <h3>{props.title}</h3>
        <button type="button" onClick={() => setAll(true)}>All</button>
        <button type="button" onClick={() => setAll(false)}>None</button>
      </header>
      <For each={values()} fallback={<p class="empty">Nothing yet</p>}>
        {(value) => {
          const option = () => props.options.find((option) => option.value === value)
          return (
            <Checkbox.Root
              checked={props.isChecked(value)}
              onCheckedChange={(details) => props.onChange(value, details.checked === true)}
            >
              <Checkbox.Control>
                <Checkbox.Indicator>✓</Checkbox.Indicator>
              </Checkbox.Control>
              <Checkbox.Label>
                <Show when={props.icon} fallback={
                  <Show when={option()?.color}>
                    <span class="dot" style={{ background: option()?.color }} />
                  </Show>
                }>
                  {props.icon!(value)}
                </Show>
                <span class="label">{option()?.label}</span>
                <Show when={option()?.count !== undefined}>
                  <span class="count">{option()?.count}</span>
                </Show>
              </Checkbox.Label>
              <Checkbox.HiddenInput />
            </Checkbox.Root>
          )
        }}
      </For>
    </section>
  )
}
