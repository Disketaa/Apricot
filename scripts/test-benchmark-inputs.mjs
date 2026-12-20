import assert from "node:assert/strict";

import {
  resolveBenchmarkInputs,
  sourceForJob,
  summarizeInputAssignment,
} from "../src/features/benchmark/benchmarkInputs.ts";
import { createWorkerQueue, runQueuedWorker } from "../src/features/project-macros/workerQueue.ts";

// --- Input resolution: distinct, reference first, order stable ---
const a = "C:\\photos\\a.jpg";
const b = "C:\\photos\\b.jpg";
const c = "C:\\photos\\c.jpg";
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

console.log("Benchmark input assignment checks passed");
