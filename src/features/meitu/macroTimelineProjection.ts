import type { MacroAction } from "./macroModel";
import type { MacroFrameMetadata } from "./macroTimeline";

// Sample by frame order so actions sharing a projected timestamp remain reachable.
export function hoverFrames(frames: MacroFrameMetadata[], from: string | null, to: string) {
  const start = frames.findIndex((frame) => frame.id === from);
  const end = frames.findIndex((frame) => frame.id === to);
  if (start < 0 || end < 0 || start === end) return [to];
  const count = Math.min(6, Math.abs(end - start));
  return Array.from(
    { length: count },
    (_, i) => frames[start + Math.round(((end - start) * (i + 1)) / count)].id
  );
}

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
    const wait = action.wait;
    let delayMs = action.delayMs;
    if (wait) {
      delayMs =
        wait.mode === "immediate" ? 0 : wait.mode === "fixed" ? wait.fixedMs : wait.timeoutMs;
    }
    if (action.enabled && action.wait) elapsed += delayMs;
    return { ...action, delayMs, timelineMs: position };
  });
  // Stretch recorded intervals onto the edited timeline without moving the
  // action markers. Recording samples cannot extend the scenario.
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
        return [{ ...frame, timelineMs: Math.min(elapsed, recordingTime(frame.timelineMs)) }];
      }
      if (!frame.actionId) return [{ ...frame }];
      const position = positions.get(frame.actionId);
      return position === undefined ? [] : [{ ...frame, timelineMs: position }];
    })
    .sort((a, b) => a.timelineMs - b.timelineMs || a.capturedAt - b.capturedAt);
  return { actions: projectedActions, frames: projectedFrames, duration: elapsed };
};
