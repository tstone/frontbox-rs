/** A time, to the millisecond */
export const round = (seconds: number) => Math.round(seconds * 1000) / 1000

/** A detected tempo, to a hundredth of a beat a minute: finer than that drifts less than a millisecond a minute */
export const roundBpm = (bpm: number) => Math.round(bpm * 100) / 100

/** How close a detected tempo is to a whole number for it to most likely be that one, in beats a minute */
const WHOLE_BPM_WITHIN = 0.25

/**
 * The tempo a detected one most likely is: the whole number it's close to, as a track made in a DAW is at one, or else
 * as detected, as a played one can be anywhere
 */
export const likelyBpm = (bpm: number) => (Math.abs(bpm - Math.round(bpm)) <= WHOLE_BPM_WITHIN ? Math.round(bpm) : roundBpm(bpm))
