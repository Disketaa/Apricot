import type { MacroAction } from "./macroModel";
import type { MacroFrameMetadata } from "./macroTimeline";

/**
 * Project snapshots onto playback timing without changing their recorded
 * timestamps. Computed execution time is derived from action delays (enabled
 * actions only). Recording samples follow the surrounding actions. Manual captures keep their
 * recorded (or user-moved) position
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
  // Stretch recorded intervals onto the edited timeline without moving the
  // action markers. Keep the final processing frames after the last input.
  const anchors = actions
    .flatMap((action, index) =>
      action.enabled && action.timelineMs !== undefined
        ? [{ recorded: action.timelineMs, planned: projectedActions[index].timelineMs }]
        : []
    )
    .sort((a, b) => a.recorded - b.recorded);
  const recordingTime = (time: number) => {
    const next = anchors.findIndex((anchor) => anchor.recorded > time);
    if (next === -1) {
      const last = anchors[anchors.length - 1];
      return last ? last.planned + time - last.recorded : time;
    }
    const left = anchors[next - 1] ?? { recorded: 0, planned: 0 };
    const right = anchors[next];
    const fraction = (time - left.recorded) / (right.recorded - left.recorded);
    return left.planned + fraction * (right.planned - left.planned);
  };
  const projectedFrames = frames
    .flatMap((frame) => {
      if (frame.kind === "recording") {
        return [{ ...frame, timelineMs: recordingTime(frame.timelineMs) }];
      }
      if (!frame.actionId) return [{ ...frame }];
      const position = positions.get(frame.actionId);
      return position === undefined ? [] : [{ ...frame, timelineMs: position }];
    })
    .sort((a, b) => a.timelineMs - b.timelineMs || a.capturedAt - b.capturedAt);
  return { actions: projectedActions, frames: projectedFrames, duration: elapsed };
};
