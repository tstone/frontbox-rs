import { Menu } from '@ark-ui/solid/menu'
import { Tabs } from '@ark-ui/solid/tabs'
import { createSignal, For, onCleanup } from 'solid-js'
import { Dynamic, Portal } from 'solid-js/web'
import { machine, startConsole } from './state/console'
import type { ConnectionStatus } from './state/socket'
import { headerTakenBy, setHeaderSlot } from './components/HeaderTakeover'
import DisconnectedOverlay from './components/DisconnectedOverlay'
import HistoryControls from './components/HistoryControls'
import Logo from './components/Logo'
import { ChevronDown } from './components/icons'
import { isMenu, isTab, nav, tabs, type NavMenu as NavMenuDefinition } from './tabs'
import './App.css'

const connectionLabels: Record<ConnectionStatus, string> = {
  connecting: 'Connecting',
  connected: 'Connected',
  disconnected: 'Disconnected',
}

function App() {
  onCleanup(startConsole())

  // the active tab lives in the URL hash so a reload lands on the same tab. A tab can add to it after a slash, such as
  // the scene that's open, which coming back to the tab returns to.
  const tabFromHash = () => (tabs.find((t) => location.hash === `#${t.id}` || location.hash.startsWith(`#${t.id}/`)) ?? tabs[0]).id
  const [active, setActive] = createSignal(tabFromHash())
  const lastHash: Record<string, string> = {}
  const onHashChange = () => setActive(tabFromHash())
  window.addEventListener('hashchange', onHashChange)
  onCleanup(() => window.removeEventListener('hashchange', onHashChange))
  const choose = (tab: string) => {
    lastHash[active()] = location.hash
    location.hash = lastHash[tab] ?? tab
  }

  return (
    <Tabs.Root
      class="app"
      value={active()}
      onValueChange={(details) => choose(details.value)}
      // tabs mount on first visit and then stay mounted, so their UI state survives switching
      lazyMount
    >
      <header class="app-header" classList={{ 'app-header-taken': headerTakenBy(active()) }}>
        <Logo />
        {/* a tab's own controls, such as an open scene's, which stand in for the tabs while it's showing */}
        <div class="app-header-slot" ref={setHeaderSlot} />
        <Tabs.List>
          {/* grouped by what they show, with the history controls in with the live tabs whose history they clear */}
          <For each={nav}>
            {(group) => (
              <div class="tab-group" data-group={group.group}>
                <For each={group.entries}>
                  {(entry) =>
                    isMenu(entry) ? (
                      <NavMenu menu={entry} active={active()} onChoose={choose} />
                    ) : (
                      <Tabs.Trigger value={entry.id}>{entry.label}</Tabs.Trigger>
                    )
                  }
                </For>
                {group.group === 'live' && <HistoryControls />}
              </div>
            )}
          </For>
        </Tabs.List>
        <span class="connection" data-status={machine.connection}>
          <span class="dot" />
          {connectionLabels[machine.connection]}
        </span>
      </header>
      <For each={tabs}>
        {(tab) => (
          <Tabs.Content value={tab.id}>
            <Dynamic component={tab.component} />
          </Tabs.Content>
        )}
      </For>
      <DisconnectedOverlay />
    </Tabs.Root>
  )
}

/**
 * A menu of tabs in the tab bar, which looks like a tab and is selected while one of its tabs is showing. That tab is
 * marked in the menu.
 */
function NavMenu(props: { menu: NavMenuDefinition; active: string; onChoose: (tab: string) => void }) {
  const selected = () => props.menu.items.some((item) => isTab(item) && item.id === props.active)
  return (
    <Menu.Root positioning={{ placement: 'bottom-start' }} onSelect={(details) => props.onChoose(details.value)}>
      <Menu.Trigger class="nav-menu-trigger" data-selected={selected() ? '' : undefined}>
        {props.menu.label}
        <ChevronDown size={14} aria-hidden="true" />
      </Menu.Trigger>
      <Portal>
        <Menu.Positioner>
          <Menu.Content class="nav-menu">
            <For each={props.menu.items}>
              {(item) => (
                <Menu.Item
                  value={isTab(item) ? item.id : item.label}
                  disabled={!isTab(item)}
                  data-current={isTab(item) && item.id === props.active ? '' : undefined}
                >
                  <Menu.ItemText>{item.label}</Menu.ItemText>
                </Menu.Item>
              )}
            </For>
          </Menu.Content>
        </Menu.Positioner>
      </Portal>
    </Menu.Root>
  )
}

export default App
