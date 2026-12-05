import { Checkbox } from '@ark-ui/solid/checkbox'
import { For, Show, type JSX } from 'solid-js'
import './FilterList.css'

export type FilterOption = {
  value: string
  label: string
  count?: number
  /** CSS color for a leading dot */
  color?: string
  /** Leads the label in place of a dot */
  icon?: JSX.Element
}

type Props = {
  title: string
  options: FilterOption[]
  isChecked: (value: string) => boolean
  onChange: (value: string, checked: boolean) => void
}

export default function FilterList(props: Props) {
  const setAll = (checked: boolean) => props.options.forEach((o) => props.onChange(o.value, checked))

  return (
    <section class="filter-list">
      <header>
        <h3>{props.title}</h3>
        <button type="button" onClick={() => setAll(true)}>All</button>
        <button type="button" onClick={() => setAll(false)}>None</button>
      </header>
      <For each={props.options} fallback={<p class="empty">Nothing yet</p>}>
        {(option) => (
          <Checkbox.Root
            checked={props.isChecked(option.value)}
            onCheckedChange={(details) => props.onChange(option.value, details.checked === true)}
          >
            <Checkbox.Control>
              <Checkbox.Indicator>✓</Checkbox.Indicator>
            </Checkbox.Control>
            <Checkbox.Label>
              <Show when={option.color && !option.icon}>
                <span class="dot" style={{ background: option.color }} />
              </Show>
              {option.icon}
              <span class="label">{option.label}</span>
              <Show when={option.count !== undefined}>
                <span class="count">{option.count}</span>
              </Show>
            </Checkbox.Label>
            <Checkbox.HiddenInput />
          </Checkbox.Root>
        )}
      </For>
    </section>
  )
}
