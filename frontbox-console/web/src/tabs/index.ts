import type { Component } from 'solid-js'
import MachineTab from './machine/MachineTab'
import SystemsTab from './systems/SystemsTab'
import StatesTab from './states/StatesTab'
import EventsTab from './events/EventsTab'
import ReactionsTab from './reactions/ReactionsTab'
import ConfigTab from './config/ConfigTab'
import ColorTab from './color/ColorTab'
import MetricsTab from './metrics/MetricsTab'
import ResourcesTab from './resources/ResourcesTab'

export type TabDefinition = {
  /** Used in the URL hash, so keep it stable */
  id: string
  label: string
  component: Component
}

const machine: TabDefinition = { id: 'machine', label: 'Machine', component: MachineTab }
const systems: TabDefinition = { id: 'systems', label: 'Systems', component: SystemsTab }
const states: TabDefinition = { id: 'states', label: 'States', component: StatesTab }
const events: TabDefinition = { id: 'events', label: 'Events', component: EventsTab }
const reactions: TabDefinition = { id: 'reactions', label: 'Reactions', component: ReactionsTab }
const config: TabDefinition = { id: 'config', label: 'Config', component: ConfigTab }
const color: TabDefinition = { id: 'color', label: 'Color Calibration', component: ColorTab }
const metrics: TabDefinition = { id: 'metrics', label: 'Metrics', component: MetricsTab }
const resources: TabDefinition = { id: 'resources', label: 'Resources', component: ResourcesTab }

/** Every tab. The first is the default. */
export const tabs: TabDefinition[] = [machine, systems, states, events, reactions, config, color, metrics, resources]

/** An item in a menu: a tab, or one with only a label, which is shown but can't be chosen yet */
export type MenuItem = TabDefinition | { label: string }

export type NavMenu = { label: string; items: MenuItem[] }

/** Something in the tab bar: a tab, or a menu of tabs */
export type NavEntry = TabDefinition | NavMenu

/**
 * What the tab bar shows, by group:
 * - `live`: the machine as it is now, with the recent history that led to it. The history controls go with these, as
 *   clearing the history clears theirs.
 * - `authoring`: making content for the machine.
 * - `history`: stored over time, outside the console.
 * - `setup`: how the machine is set up.
 */
export type NavGroup = 'live' | 'authoring' | 'history' | 'setup'

/** Order here is the order in the tab bar */
export const nav: { group: NavGroup; entries: NavEntry[] }[] = [
  {
    group: 'live',
    entries: [machine, { label: 'Status', items: [systems, states, events, reactions] }],
  },
  { group: 'authoring', entries: [resources] },
  { group: 'history', entries: [metrics] },
  { group: 'setup', entries: [{ label: 'Setup', items: [config, color] }] },
]

export const isMenu = (entry: NavEntry): entry is NavMenu => 'items' in entry
export const isTab = (item: MenuItem): item is TabDefinition => 'id' in item
