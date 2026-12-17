import assert from "node:assert/strict";

import { projectMacroTimeline } from "../src/features/meitu/macroTimelineProjection.ts";

const tap = (id, delayMs, enabled = true) => ({
  id,
  delayMs,
  enabled,
  type: "tap",
  name: id,
  x: 0,
  y: 0,
});
const swipe = { ...tap("swipe", 1000), type: "swipe", x2: 1, y2: 1, durationMs: 500 };
const manual = { id: "manual", scenarioId: "s", kind: "manual", timelineMs: 9000, capturedAt: 123 };
const after = {
  id: "after",
  scenarioId: "s",
  kind: "afterAction",
  actionId: "swipe",
  timelineMs: 0,
  capturedAt: 456,
};
const result = projectMacroTimeline(
  [tap("off", 5000, false), swipe, tap("end", 250)],
  [manual, after]
);
assert.equal(result.actions[1].timelineMs, 1000);
assert.equal(result.actions[2].timelineMs, 1750);
assert.equal(result.duration, 1750);
assert.equal(result.frames.find((frame) => frame.id === "after").timelineMs, 1500);
assert.equal(result.frames.find((frame) => frame.id === "manual").timelineMs, 9000);
assert.equal(result.frames.find((frame) => frame.id === "manual").capturedAt, 123);
assert.equal(projectMacroTimeline([tap("off", 5000, false)], []).duration, 0);
assert.equal(projectMacroTimeline([{ ...swipe, durationMs: 2000 }], []).duration, 1500);
console.log("Macro timeline projection checks passed");
