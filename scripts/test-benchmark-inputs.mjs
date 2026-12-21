import assert from "node:assert/strict";

import {
  resolveBenchmarkInputs,
  sourceForJob,
  summarizeInputAssignment,
  validTemplateBatch,
} from "../src/features/benchmark/benchmarkInputs.ts";
import { createWorkerQueue, runQueuedWorker } from "../src/features/project-macros/workerQueue.ts";
import { enabledSteps } from "../src/features/meitu/macroModel.ts";

// --- Input resolution: distinct, reference first, order stable ---
const a = "C:\\photos\\a.jpg";
const b = "C:\\photos\\b.jpg";
const c = "C:\\photos\\c.jpg";
assert.equal(validTemplateBatch(true, 1, 3, 1), true);
assert.equal(validTemplateBatch(false, 1, 1, 1), true);
assert.equal(validTemplateBatch(false, 1, 3, 1), false);
assert.equal(validTemplateBatch(true, 2, 3, 1), true);
assert.equal(validTemplateBatch(true, 3, 3, 1), true);
assert.equal(validTemplateBatch(false, 3, 1, 1), false);
for (const workers of [0, 1.5, 4]) assert.equal(validTemplateBatch(true, workers, 3, 1), false);
assert.equal(validTemplateBatch(true, 1, 3, 2), false);
for (const count of [0, 1.5, 101]) assert.equal(validTemplateBatch(true, 1, count, 1), false);
assert.deepEqual(resolveBenchmarkInputs(a, [b, c, b, a]), [a, b, c]);
assert.deepEqual(resolveBenchmarkInputs(a, []), [a]);

// --- Job assignment: cycling distinct inputs ---
const inputs = [a, b, c];
assert.deepEqual(
  Array.from({ length: 7 }, (_, job) => sourceForJob(inputs, job)),
  [a, b, c, a, b, c, a]
);

// --- Single-reference mode: every job opens the same source ---
assert.deepEqual(
  Array.from({ length: 5 }, (_, job) => sourceForJob([a], job)),
  [a, a, a, a, a]
);

// --- Repeated references across jobs collapse to distinct count 1 ---
const single = summarizeInputAssignment([a, a, a], 3);
assert.equal(single.distinct, 1);
assert.deepEqual(single.perSource, [{ source: a, jobs: [1, 2, 3] }]);

// --- Summary: actual distinct count and per-source job mapping ---
const summary = summarizeInputAssignment(inputs, 7);
assert.equal(summary.distinct, 3);
assert.deepEqual(summary.perSource, [
  { source: a, jobs: [1, 4, 7] },
  { source: b, jobs: [2, 5] },
  { source: c, jobs: [3, 6] },
]);

// --- Dynamic worker scheduling: each queued job gets its assigned source ---
const checkAssignments = async (workerCount, totalPhotos, jobInputs) => {
  const processed = [];
  const queue = createWorkerQueue(totalPhotos, () => false);
  await Promise.all(
    Array.from({ length: workerCount }, (_, worker) =>
      runQueuedWorker(worker, queue, async (_worker, job) => {
        processed.push([job, sourceForJob(jobInputs, job)]);
        return true;
      })
    )
  );
  processed.sort((x, y) => x[0] - y[0]);
  assert.equal(processed.length, totalPhotos);
  assert.deepEqual(
    processed.map(([, source]) => source),
    Array.from({ length: totalPhotos }, (_, job) => sourceForJob(jobInputs, job))
  );
};
await checkAssignments(1, 2, inputs);
await checkAssignments(2, 5, inputs);
await checkAssignments(3, 4, [a, b]);

// --- Scheduling stops on failure: workers stop pulling new jobs ---
{
  const queue = createWorkerQueue(10, () => false);
  const seen = [];
  await Promise.all(
    [0, 1].map((worker) =>
      runQueuedWorker(worker, queue, async (_worker, job) => {
        seen.push(job);
        return job === 0;
      })
    )
  );
  assert.ok(seen.length < 10, `expected early stop, saw ${seen.length} jobs`);
}

// --- Abort-like shouldStop: no further jobs are dispatched ---
{
  const queue = createWorkerQueue(5, () => true);
  let ran = 0;
  await Promise.all(
    [0, 1].map((worker) =>
      runQueuedWorker(worker, queue, async () => {
        ran++;
        return true;
      })
    )
  );
  assert.equal(ran, 0);
}

// --- Replay payload parity: identical fresh fixtures in both modes ---
const replayTap = (id, delayMs, enabled = true, wait) => ({
  id,
  type: "tap",
  name: id,
  enabled,
  x: 0.125,
  y: 0.25,
  delayMs,
  ...(wait ? { wait } : {}),
});
const adaptiveWait = {
  mode: "change",
  fixedMs: 0,
  stabilityMs: 1500,
  timeoutMs: 60000,
  retryCount: 2,
  retryIntervalMs: 720,
  region: { x: 0.2, y: 0.2, width: 0.5, height: 0.5 },
};
const benchmarkScenario = {
  id: "scenario",
  name: "Scenario",
  width: 1080,
  height: 1920,
  steps: [
    replayTap("first", 250),
    replayTap("disabled", 900, false),
    {
      ...replayTap("swipe", 400, true, adaptiveWait),
      type: "swipe",
      x2: 0.75,
      y2: 0.8,
      durationMs: 700,
    },
    replayTap("last", 1200, true, {
      mode: "fixed",
      fixedMs: 500,
      stabilityMs: 1500,
      timeoutMs: 5000,
    }),
  ],
};
// This is the same snapshot shape produced by instantiateMacro: a new instance
// identity and sourceMacroId, with the source steps copied unchanged.
const projectSnapshot = {
  ...benchmarkScenario,
  id: "project-instance",
  sourceMacroId: benchmarkScenario.id,
  steps: benchmarkScenario.steps.map((step) => ({ ...step })),
};
const replayPayload = (scenario) => ({
  steps: enabledSteps(scenario),
  width: scenario.width,
  height: scenario.height,
});
assert.deepEqual(replayPayload(projectSnapshot), replayPayload(benchmarkScenario));
assert.deepEqual(
  replayPayload(JSON.parse(JSON.stringify(projectSnapshot))),
  replayPayload(benchmarkScenario)
);
const [first, swipe, last] = replayPayload(benchmarkScenario).steps;
assert.equal(first.delayMs, 250);
assert.equal(swipe.durationMs, 700);
assert.deepEqual(swipe.wait.region, adaptiveWait.region);
assert.equal(last.wait.fixedMs, 500);
assert.equal(replayPayload(benchmarkScenario).steps.length, 3);

console.log("Benchmark input assignment and replay parity checks passed");
