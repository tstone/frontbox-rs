import { createListCollection, Select } from '@ark-ui/solid/select'
import { createMemo, For, Show } from 'solid-js'
import * as icons from '../../components/icons'
import { fontFamily, fontPreviewSize } from '../../state/contentFonts'
import ScenePortal from './ScenePortal'

/** What a preview shows when the text has no words of its own */
const SAMPLE = 'AaBbCc 0123'

/** The most characters of the text's own words a preview shows */
const SAMPLE_LENGTH = 24

type FontOption = { value: string; label: string; group?: string }

/**
 * Picks a font from a list that shows `sample`, the text's own words, in each, with buttons beside it that step to the
 * font before or after, to see each on the preview in turn
 */
export function FontPicker(props: { label: string; options: FontOption[]; value: string; sample: string; onChange: (value: string) => void }) {
  const collection = createMemo(() => createListCollection({ items: props.options }))
  const groups = createMemo(() => [...new Set(props.options.map((option) => option.group))])
  const inGroup = (group: string | undefined) => props.options.filter((option) => option.group === group)
  const sample = () => {
    const line = props.sample.split('\n')[0].trim()
    return line === '' ? SAMPLE : line.slice(0, SAMPLE_LENGTH)
  }
  const index = () => props.options.findIndex((option) => option.value === props.value)
  // wraps around, and from a font that isn't listed goes to the first or last
  const step = (by: number) => {
    const count = props.options.length
    if (count === 0) return
    const from = index() === -1 ? (by > 0 ? -1 : 0) : index()
    props.onChange(props.options[(from + by + count) % count].value)
  }
  const preview = (name: string) => (
    <span class="scene-font-sample" style={{ 'font-family': `'${fontFamily(name)}', sans-serif`, 'font-size': fontPreviewSize(name) }}>
      {sample()}
    </span>
  )
  const item = (option: FontOption) => (
    <Select.Item item={option} class="scene-font-item">
      <span class="scene-font-item-text">
        {preview(option.value)}
        <Select.ItemText class="scene-font-name">{option.label}</Select.ItemText>
      </span>
      <Select.ItemIndicator>
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M3 8.5l3.5 3.5L13 5" />
        </svg>
      </Select.ItemIndicator>
    </Select.Item>
  )
  return (
    <div class="scene-font-picker">
      <Select.Root
        class="scene-dropdown"
        collection={collection()}
        value={[props.value]}
        onValueChange={(details) => details.value[0] !== undefined && props.onChange(details.value[0])}
        positioning={{ sameWidth: true }}
      >
        <Select.Control>
          <Select.Trigger aria-label={props.label}>
            <Select.ValueText />
            <Select.Indicator>
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path d="M4 6l4 4 4-4" />
              </svg>
            </Select.Indicator>
          </Select.Trigger>
        </Select.Control>
        <ScenePortal>
          <Select.Positioner>
            <Select.Content class="scene-dropdown-list scene-font-list">
              <For each={groups()}>
                {(group) => (
                  <Show when={group !== undefined} fallback={<For each={inGroup(undefined)}>{item}</For>}>
                    <Select.ItemGroup>
                      <Select.ItemGroupLabel>{group}</Select.ItemGroupLabel>
                      <For each={inGroup(group)}>{item}</For>
                    </Select.ItemGroup>
                  </Show>
                )}
              </For>
            </Select.Content>
          </Select.Positioner>
        </ScenePortal>
      </Select.Root>
      <button type="button" class="scene-icon-button" aria-label={`Previous ${props.label.toLowerCase()}`} title="Previous" disabled={props.options.length < 2} onClick={() => step(-1)}>
        <icons.ChevronLeft aria-hidden="true" />
      </button>
      <button type="button" class="scene-icon-button" aria-label={`Next ${props.label.toLowerCase()}`} title="Next" disabled={props.options.length < 2} onClick={() => step(1)}>
        <icons.ChevronRight aria-hidden="true" />
      </button>
    </div>
  )
}
