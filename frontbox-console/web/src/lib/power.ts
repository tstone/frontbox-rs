import { machine, sendToMachine } from '../state/console'
import type { ExpAddress } from '../types/generated/ExpAddress'
import type { PowerFilterStatus } from '../types/generated/PowerFilterStatus'
import type { PowerFilters } from '../types/generated/PowerFilters'

/** The state `PowerFilterSystem` publishes, by its type name */
const POWER_FILTERS = 'frontbox_core::provided::PowerFilters'

/** A power filter board's outputs, in the order it reports them, as `PowerOutput::label` names them */
export const POWER_OUTPUTS = ['HV 1', 'HV 2', 'Cabinet', 'Backbox', 'Playfield', 'CPU']

/** What the board at this address last reported, or undefined until the machine publishes it */
export function powerFilterStatus(address: ExpAddress): PowerFilterStatus | undefined {
  const filters = machine.states[POWER_FILTERS] as PowerFilters | undefined
  return filters?.boards.find(
    (board) => board.address.board_address === address.board_address && board.address.breakout === address.breakout,
  )
}

/** Whether the output had voltage at the board's last reading, so its fuse is intact */
export function isFuseIntact(fuses: number, output: number): boolean {
  return (fuses & (1 << output)) !== 0
}

/** The labels of the outputs without voltage at the board's last reading */
export function blownFuses(status: PowerFilterStatus | undefined): string[] {
  const fuses = status?.reading?.fuses
  if (fuses === undefined) return []
  return POWER_OUTPUTS.filter((_, output) => !isFuseIntact(fuses, output))
}

/** Whether the board needs looking at: it isn't answering, or an output has no voltage */
export function powerFilterFault(status: PowerFilterStatus | undefined): boolean {
  return status !== undefined && (!status.answering || blownFuses(status).length > 0)
}

/** Whether any board in the hardware definition needs looking at */
export function anyPowerFilterFault(): boolean {
  const filters = machine.states[POWER_FILTERS] as PowerFilters | undefined
  return filters?.boards.some(powerFilterFault) ?? false
}

/** A short summary for the board's row */
export function describePowerFilter(status: PowerFilterStatus | undefined): string {
  if (status === undefined) return 'Waiting for the machine'
  if (!status.answering) return 'Not answering'
  if (status.reading === null) return 'Waiting for a reading'
  const blown = blownFuses(status)
  return blown.length === 0 ? 'All fuses OK' : `${blown.join(', ')} blown`
}

/** Ask the machine to read every power filter board now */
export function readPowerFilters() {
  sendToMachine({ type: 'ReadPowerFilters' })
}
