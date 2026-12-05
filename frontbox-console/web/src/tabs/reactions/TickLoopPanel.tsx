import { For, Match, Show, Switch } from 'solid-js'
import InfoTip from '../../components/InfoTip'
import SystemLink from '../../components/SystemLink'
import { formatElapsed } from '../../lib/format'
import { machine } from '../../state/console'
import type { TickMember } from '../../types/generated/TickMember'
import { formatDuration } from './describe'

const LIMITS =
  'Ticks run every system’s on_tick and on_render, so they’re summed up here rather than listed. Only what a tick ' +
  'sent a trace for or queued work for is seen, so a system that only does work no trace shows isn’t a member. How ' +
  'long each system takes on a tick isn’t known yet, only how long the whole tick takes. LED changes are only traced ' +
  'in debug builds.'

/**
 * The shape of the tick loop: which systems do what on ticks, and how often, with the tick rate and how long ticks
 * take, and the history of changes to it, newest first
 */
export default function TickLoopPanel(props: { open: boolean }) {
  const loop = () => machine.tick_loop
  const stats = () => loop().stats
  // the stretch in progress, which comes with the stats, then the rest
  const history = () => (stats().stretch ? [stats().stretch!, ...loop().history] : loop().history)

  return (
    <details class="tick-loop" open={props.open}>
      <summary>
        <span class="tick-loop-title">Tick loop</span>
        <span class="tick-loop-stats mono">
          {stats().ticks_per_second.toFixed(1)} ticks/s · {formatDuration(stats().duration_avg_us)} avg,{' '}
          {formatDuration(stats().duration_max_us)} max · queue {stats().queue_depth_avg.toFixed(1)}
        </span>
        <InfoTip text={LIMITS} />
      </summary>
      <div class="tick-loop-body">
        <section class="tick-loop-members">
          <For each={loop().members} fallback={<p class="empty">No system has done anything on a tick yet.</p>}>
            {(member) => (
              <div class="tick-member">
                <span class="who">
                  <Who member={member} />
                </span>
                <span class="effect">{member.effect}</span>
                <span class="rate mono">{rateText(member.per_second, stats().ticks_per_second)}</span>
              </div>
            )}
          </For>
        </section>
        <ol class="tick-loop-history">
          <For each={history()}>
            {(entry) => (
              <li>
                <Switch>
                  <Match when={entry.kind === 'Changed' && entry}>
                    {(change) => (
                      <>
                        <span class="time mono">{formatElapsed(change().at_ms)}</span>
                        <span class="changes">
                          <For each={change().joined}>
                            {(member) => (
                              <span class="joined">
                                <Who member={member} /> joined ({member.effect})
                              </span>
                            )}
                          </For>
                          <For each={change().left}>
                            {(member) => (
                              <span class="left">
                                <Who member={member} /> left ({member.effect})
                              </span>
                            )}
                          </For>
                        </span>
                      </>
                    )}
                  </Match>
                  <Match when={entry.kind === 'Steady' && entry}>
                    {(steady) => (
                      <>
                        <span class="time mono">{formatElapsed(steady().from_ms)}</span>
                        <span class="steady">
                          {steady().to_ms === null ? 'Steady, so far' : `Steady for ${seconds(steady().to_ms! - steady().from_ms)}`} ·{' '}
                          {steady().ticks.toLocaleString()} ticks · {formatDuration(steady().duration_avg_us)} avg,{' '}
                          {formatDuration(steady().duration_max_us)} max
                        </span>
                      </>
                    )}
                  </Match>
                </Switch>
              </li>
            )}
          </For>
        </ol>
      </div>
    </details>
  )
}

/** The system a member is, or the run loop for what no system is known to have done */
function Who(props: { member: TickMember }) {
  return <Show when={props.member.system} fallback={<>Run loop</>}>{(id) => <SystemLink id={id()} />}</Show>
}

/** How often a member is done: "every tick", "3.0/s, every ~10 ticks", "every ~4 s" */
function rateText(perSecond: number, ticksPerSecond: number): string {
  if (perSecond <= 0) return ''
  if (ticksPerSecond > 0 && perSecond >= ticksPerSecond * 0.9) return 'every tick'
  if (perSecond < 1) return `every ~${Math.round(1 / perSecond)} s`
  const ticks = ticksPerSecond > 0 ? `, every ~${Math.round(ticksPerSecond / perSecond)} ticks` : ''
  return `${perSecond.toFixed(1)}/s${ticks}`
}

/** A span of milliseconds, in seconds or minutes */
function seconds(ms: number): string {
  return ms < 60_000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.floor(ms / 60_000)} min ${Math.round((ms % 60_000) / 1000)} s`
}
