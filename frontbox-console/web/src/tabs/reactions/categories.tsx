import { Dynamic } from 'solid-js/web'
import {
  Activity,
  CirclePlus,
  CircleX,
  Cog,
  Database,
  KeyRound,
  ListOrdered,
  Power,
  Repeat2,
  Send,
  Terminal,
  Timer,
  ToggleRight,
  Zap,
} from '../../components/icons'
import type { TraceRecord } from '../../types/generated/TraceRecord'
import type { WorkRecord } from '../../types/generated/WorkRecord'
import { isConsoleCommand } from './describe'

/** What a row in the tree is about, which picks its icon */
export type RowCategory =
  | 'tick'
  | 'timer'
  | 'switch'
  | 'console'
  | 'event'
  | 'state'
  | 'slot'
  | 'spawn'
  | 'despawn'
  | 'activity'
  | 'routine'
  | 'driver'
  | 'status'
  | 'other'

/** Each category's name, icon, and color. The colors are the log's (`--cat-*`), as in Events. */
export const CATEGORIES: Record<RowCategory, { label: string; icon: typeof Zap; color: string }> = {
  tick: { label: 'Tick', icon: Repeat2, color: 'var(--cat-system)' },
  timer: { label: 'Timer', icon: Timer, color: 'var(--cat-driver)' },
  switch: { label: 'Switch', icon: ToggleRight, color: 'var(--cat-switch)' },
  console: { label: 'Console command', icon: Terminal, color: 'var(--cat-switch)' },
  event: { label: 'Event', icon: Send, color: 'var(--cat-event)' },
  state: { label: 'State', icon: Database, color: 'var(--cat-system)' },
  slot: { label: 'Slot', icon: KeyRound, color: 'var(--cat-system)' },
  spawn: { label: 'Spawn', icon: CirclePlus, color: 'var(--cat-system)' },
  despawn: { label: 'Despawn', icon: CircleX, color: 'var(--cat-system)' },
  activity: { label: 'Activity', icon: Power, color: 'var(--cat-system)' },
  routine: { label: 'Routine', icon: ListOrdered, color: 'var(--cat-system)' },
  driver: { label: 'Driver', icon: Zap, color: 'var(--cat-driver)' },
  status: { label: 'Status', icon: Activity, color: 'var(--cat-status)' },
  other: { label: 'Other', icon: Cog, color: 'var(--cat-system)' },
}

/** A category's icon in its color, named in its tooltip */
export function CategoryIcon(props: { category: RowCategory }) {
  const category = () => CATEGORIES[props.category]
  return (
    <span class="category-icon" title={category().label} style={{ color: category().color }}>
      <Dynamic component={category().icon} size={14} aria-hidden="true" />
    </span>
  )
}

export function workCategory(work: WorkRecord): RowCategory {
  const label = work.label
  if (isConsoleCommand(work)) return 'console'
  if (label === 'Tick') return 'tick'
  if (label.includes('Timer')) return 'timer'
  if (label === 'SwitchStateChange' || label === 'SyncSwitchStates') return 'switch'
  if (label.startsWith('EmitEvent')) return 'event'
  if (label === 'SetState') return 'state'
  if (label.startsWith('Spawn') || label === 'ReplaceSystem') return 'spawn'
  if (label.startsWith('Despawn')) return 'despawn'
  if (label === 'ActivateChild' || label === 'DeactivateChild' || label === 'SystemActivityChanged') return 'activity'
  if (label.includes('Routine')) return 'routine'
  if (label === 'DriverModeChange') return 'driver'
  return 'other'
}

export function traceCategoryOf(record: TraceRecord): RowCategory {
  const variant = Object.keys(record.event)[0]
  if (variant === 'Event') return 'event'
  if (variant === 'SwitchStateChange') return 'switch'
  if (variant.startsWith('Driver')) return 'driver'
  if (variant.startsWith('Timer')) return 'timer'
  if (variant.startsWith('Routine')) return 'routine'
  if (variant === 'SystemSpawned') return 'spawn'
  if (variant === 'SystemDespawned') return 'despawn'
  if (variant === 'SystemActiveStateChange') return 'activity'
  if (variant === 'StateChange') return 'state'
  if (variant === 'SlotChange') return 'slot'
  if (variant === 'SystemStatusReported') return 'status'
  return 'other'
}
