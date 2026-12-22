import {
  nextWait,
  limitWait,
  migrateWait,
  enabledSteps,
} from "../src/features/meitu/macroModel.ts";
import assert from "node:assert/strict";

import {
  hoverFrames,
  projectMacroTimeline,
} from "../src/features/meitu/macroTimelineProjection.ts";

const historyFrames = Array.from({ length: 20 }, (_, i) => ({ id: String(i) }));
assert.deepEqual(hoverFrames(historyFrames, "2", "5"), ["3", "4", "5"]);
assert.deepEqual(hoverFrames(historyFrames, "5", "2"), ["4", "3", "2"]);
assert.deepEqual(hoverFrames(historyFrames, "5", "5"), ["5"]);
assert.deepEqual(hoverFrames(historyFrames, null, "2"), ["2"]);
const jump = hoverFrames(historyFrames, "0", "19");
assert.equal(jump.at(-1), "19");
assert.ok(jump.length > 1 && jump.length <= 6);
import { updatePreview, emptyPreview } from "../src/features/meitu/playbackPreview.ts";

const start = { index: 0, completed: false, inputAttempt: null, frameWaitMs: null, stableMs: null };
const press = { ...start, inputAttempt: 1 };
const observing = { ...start, frameWaitMs: 100 };
const retry = { ...start, inputAttempt: 2 };
const preview = (...events) => events.reduce(updatePreview, emptyPreview);
assert.deepEqual(preview(start), emptyPreview);
assert.equal(preview(press).regions.length, 0);
const repeated = preview(press, observing, retry);
assert.deepEqual(
  repeated.inputs.map((input) => input.key),
  ["0-1", "0-2"]
);
assert.equal(repeated.regions[0].retry, 1);
const stable = { ...observing, stableMs: 200 };
const reset = preview(press, observing, retry, stable, { ...stable, stableMs: 0 });
assert.equal(reset.inputs.length, 2);
assert.equal(reset.regions[0].stableMs, 0);
assert.equal(
  preview(press, observing, { ...observing, completed: true }, { ...start, index: 1 }).regions[0]
    .completed,
  true
);
assert.equal(preview(press, { ...observing, completed: true }).regions.length, 0);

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

const legacy = {
  width: 10,
  height: 20,
  steps: [tap("a", 250), tap("off", 900, false), swipe, tap("b", 12000)],
};
const migrated = migrateWait(legacy);
assert.deepEqual(migrateWait(JSON.parse(JSON.stringify(migrated))), migrated);
assert.deepEqual(
  enabledSteps(migrated).map((s) => [s.delayMs, s.wait.fixedMs]),
  [
    [250, 1000],
    [0, 12000],
    [0, 0],
  ]
);
const plan = (m) => projectMacroTimeline(m.steps, [], m.initialDelayMs);
assert.equal(plan(migrated).duration, plan(legacy).duration);
assert.deepEqual(
  plan(migrated)
    .actions.filter((s) => s.enabled)
    .map((s) => s.timelineMs),
  [250, 1250, 13750]
);
const swapped = { ...migrated, steps: [migrated.steps[2], migrated.steps[0]] };
assert.deepEqual(
  enabledSteps(swapped).map((s) => s.wait.fixedMs),
  [12000, 1000]
);
swapped.steps[0].wait.mode = "result";
assert.equal(plan(swapped).duration, 6750);
assert.equal(plan(swapped).actions[1].timelineMs, 5750);
assert.equal(enabledSteps(swapped)[1].delayMs, 0);

assert.equal(migrated.steps[0].wait.timeoutMs, 5000);
const oldWait = { mode: "change", timeoutMs: 5000, stabilityMs: 1500, fixedMs: 0 };
assert.equal(limitWait(oldWait).retryCount, 0);
assert.equal(limitWait(oldWait).retryIntervalMs, 2000);
const retries = limitWait({ ...oldWait, retryCount: 12, retryIntervalMs: 720 });
assert.equal(retries.retryCount, 10);
assert.equal(retries.retryIntervalMs, 500);
const configured = { ...swapped, steps: [{ ...swapped.steps[0], wait: retries }] };
assert.equal(plan(configured).duration, 5750);
const trimmed = projectMacroTimeline(
  [{ ...tap("last", 0), timelineMs: 200, wait: { ...oldWait, timeoutMs: 1500 } }],
  [{ ...manual, kind: "recording" }]
);
assert.equal(trimmed.frames[0].timelineMs, 1500);
assert.deepEqual(enabledSteps(JSON.parse(JSON.stringify(configured)))[0].wait, retries);
assert.equal(
  plan(configured).duration,
  plan({ ...configured, steps: [{ ...configured.steps[0], wait: oldWait }] }).duration
);
for (const mode of ["change", "result"]) {
  assert.equal(limitWait({ ...oldWait, mode, timeoutMs: 30000 }).timeoutMs, 30000);
  assert.equal(limitWait({ ...oldWait, mode, timeoutMs: 61000 }).timeoutMs, 60000);
}
assert.equal(
  limitWait({ ...migrated.steps[0].wait, mode: "result", timeoutMs: 1000, stabilityMs: 3000 })
    .timeoutMs,
  4000
);

for (const ms of [0, 2000]) {
  const original = { ...migrated.steps[0].wait, mode: ms ? "fixed" : "immediate", fixedMs: ms };
  const change = nextWait(original, 0.5);
  assert.equal(change.mode, "change");
  assert.equal(change.region.width * 0.5, change.region.height);
  const resultWait = nextWait(change, 0.5);
  assert.equal(resultWait.mode, "result");
  assert.deepEqual(resultWait.region, change.region);
  const restored = nextWait(resultWait, 0.5);
  assert.equal(restored.mode, original.mode);
  assert.equal(restored.fixedMs, ms);
}
