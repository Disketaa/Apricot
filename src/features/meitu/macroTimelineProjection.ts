import type { MacroAction } from "./macroModel";
import type { MacroFrameMetadata } from "./macroTimeline";

/** Project snapshots onto playback timing without changing their recorded timestamps. */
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
      const position =
        frame.kind === "initial" ? 0 : frame.actionId ? positions.get(frame.actionId) : undefined;
      return position === undefined ? [] : [{ ...frame, timelineMs: position }];
    })
    .sort((a, b) => a.timelineMs - b.timelineMs || a.capturedAt - b.capturedAt);
  return { actions: projectedActions, frames: projectedFrames };
};
