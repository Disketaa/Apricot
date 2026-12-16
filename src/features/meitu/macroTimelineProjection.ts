import type { MacroAction } from "./macroModel";
import type { MacroFrameMetadata } from "./macroTimeline";

const actionEnd = (action: MacroAction, timelineMs: number) =>
  action.type === "swipe" ? timelineMs + Math.min(action.durationMs, 500) : timelineMs;

/**
 * Project snapshots onto playback timing without changing their recorded
 * timestamps. Computed execution time is derived from action delays (enabled
 * actions only); frames without an actionId are manual captures whose
 * timelineMs is their actual recorded (or user-moved) position and is kept
 * as-is, including their original capturedAt.
 */
export const projectMacroTimeline = (actions: MacroAction[], frames: MacroFrameMetadata[]) => {
  let elapsed = 0;
  const positions = new Map<string, number>();
  const projectedActions = actions.map((action) => {
    elapsed += action.delayMs;
    const position = elapsed;
    if (action.type === "swipe") elapsed += Math.min(action.durationMs, 500);
    positions.set(action.id, elapsed);
    return { ...action, timelineMs: position };
  });
  const projectedFrames = frames
    .flatMap((frame) => {
      if (!frame.actionId) return [{ ...frame }];
      const position = positions.get(frame.actionId);
      return position === undefined ? [] : [{ ...frame, timelineMs: position }];
    })
    .sort((a, b) => a.timelineMs - b.timelineMs || a.capturedAt - b.capturedAt);
  const executionMs = actions.reduce(
    (latest, action) =>
      action.enabled
        ? Math.max(latest, actionEnd(action, positions.get(action.id) ?? 0))
        : latest,
    0
  );
  const duration = Math.max(
    0,
    executionMs,
    ...projectedFrames.map((frame) => frame.timelineMs)
  );
  return { actions: projectedActions, frames: projectedFrames, duration };
};
