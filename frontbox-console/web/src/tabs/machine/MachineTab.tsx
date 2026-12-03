import { Splitter } from '@ark-ui/solid/splitter'
import { Tabs } from '@ark-ui/solid/tabs'
import { createSignal, Show } from 'solid-js'
import { anyPowerFilterFault } from '../../lib/power'
import HardwareList from './HardwareList'
import MacrosPanel from './MacrosPanel'
import PlayfieldView from './PlayfieldView'
import './MachineTab.css'

type SidebarTab = 'hardware' | 'macros'

// which sidebar tab is open, remembered per browser
const TAB_KEY = 'frontbox-console.machine-sidebar'
function readTab(): SidebarTab {
  try {
    return localStorage.getItem(TAB_KEY) === 'macros' ? 'macros' : 'hardware'
  } catch {
    return 'hardware'
  }
}

export default function MachineTab() {
  const [tab, setTab] = createSignal<SidebarTab>(readTab())
  const choose = (next: SidebarTab) => {
    setTab(next)
    try {
      localStorage.setItem(TAB_KEY, next)
    } catch {
      // storage can be unavailable (private windows); the tab still opens for this session
    }
  }

  return (
    <Splitter.Root class="machine-tab" panels={[{ id: 'playfield' }, { id: 'hardware' }]} defaultSize={[70, 30]}>
      <Splitter.Panel id="playfield" class="playfield">
        <PlayfieldView />
      </Splitter.Panel>
      <Splitter.ResizeTrigger id="playfield:hardware" aria-label="Resize playfield" />
      <Splitter.Panel id="hardware">
        <Tabs.Root class="machine-sidebar pane" value={tab()} onValueChange={(details) => choose(details.value as SidebarTab)}>
          <Tabs.List class="machine-sidebar-tabs">
            <Tabs.Trigger value="hardware" class="machine-sidebar-tab">
              Hardware
              <Show when={anyPowerFilterFault()}>
                <span class="badge danger" title="A power filter board has an output without voltage, or isn't answering">
                  Power
                </span>
              </Show>
            </Tabs.Trigger>
            <Tabs.Trigger value="macros" class="machine-sidebar-tab">
              Macros
            </Tabs.Trigger>
          </Tabs.List>
          <Tabs.Content value="hardware">
            <HardwareList />
          </Tabs.Content>
          <Tabs.Content value="macros">
            <MacrosPanel />
          </Tabs.Content>
        </Tabs.Root>
      </Splitter.Panel>
    </Splitter.Root>
  )
}
