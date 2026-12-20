import type { MacroAction } from "./macroModel";
import type { MacroFrameMetadata } from "./macroTimeline";

/**
 * Project snapshots onto playback timing without changing their recorded
 * timestamps. Computed execution time is derived from action delays (enabled
 * actions only); frames without an actionId are manual captures whose
 * timelineMs is their actual recorded (or user-moved) position and is kept
 * as-is, including their original capturedAt.
 */
export const projectMacroTimeline = (
  actions: MacroAction[],
  frames: MacroFrameMetadata[],
  initialDelayMs = 0
) => {
  let elapsed = initialDelayMs;
  const positions = new Map<string, number>();
  const projectedActions = actions.map((action) => {
    if (action.enabled) elapsed += action.delayMs;
    const position = elapsed;
    if (action.enabled && action.type === "swipe") elapsed += Math.min(action.durationMs, 500);
    positions.set(action.id, elapsed);
    const delayMs = action.wait
      ? action.wait.mode === "fixed"
        ? action.wait.fixedMs
        : 0
      : action.delayMs;
    if (action.enabled && action.wait) elapsed += delayMs;
    return { ...action, delayMs, timelineMs: position };
  });
  const projectedFrames = frames
    .flatMap((frame) => {
      if (!frame.actionId) return [{ ...frame }];
      const position = positions.get(frame.actionId);
      return position === undefined ? [] : [{ ...frame, timelineMs: position }];
    })
    .sort((a, b) => a.timelineMs - b.timelineMs || a.capturedAt - b.capturedAt);
  return { actions: projectedActions, frames: projectedFrames, duration: elapsed };
};
