import assert from "node:assert/strict";

import { classifyExportJobFailure } from "../src/features/benchmark/exportOutcome.ts";
import { createWorkerQueue, runQueuedWorker } from "../src/features/project-macros/workerQueue.ts";

// --- Successful host save followed by confirmation failure: the stored photo
// stays a success, cleanup is pending, the worker is blocked ---
{
  const outcome = classifyExportJobFailure("export confirmation", true, false);
  assert.equal(outcome.countedFailed, false);
  assert.equal(outcome.failedExport, false);
  assert.equal(outcome.pendingCleanup, true);
  assert.equal(outcome.blocksWorker, true);
}

// Same regression under cancellation: a stored photo is still not a failure.
{
  const outcome = classifyExportJobFailure("export confirmation", true, true);
  assert.equal(outcome.countedFailed, false);
  assert.equal(outcome.pendingCleanup, true);
  assert.equal(outcome.blocksWorker, true);
}

// --- Store failure (host output never stored): counted failed, no cleanup owed ---
{
  const outcome = classifyExportJobFailure("export", false, false);
  assert.equal(outcome.countedFailed, true);
  assert.equal(outcome.failedExport, true);
  assert.equal(outcome.pendingCleanup, false);
  assert.equal(outcome.blocksWorker, true);
}

// --- Android save failure: export accounting, no cleanup owed ---
{
  const outcome = classifyExportJobFailure("export", false, false);
  assert.equal(outcome.failedExport, true);
  assert.equal(outcome.pendingCleanup, false);
}

// --- Open/replay failures: counted failed, no export accounting ---
for (const stage of ["opening including readiness", "replay"]) {
  const outcome = classifyExportJobFailure(stage, false, false);
  assert.equal(outcome.countedFailed, true);
  assert.equal(outcome.failedExport, false);
  assert.equal(outcome.pendingCleanup, false);
}

// --- Cancelled run before storing: not counted failed ---
{
  const outcome = classifyExportJobFailure("replay", false, true);
  assert.equal(outcome.countedFailed, false);
}

// --- Worker continuation: a blocked worker stops pulling jobs and the
// stored photo is counted successful exactly once ---
{
  const total = 4;
  let completed = 0;
  const processed = [];
  const queue = createWorkerQueue(total, () => false);
  await runQueuedWorker(0, queue, async (_worker, job) => {
    processed.push(job);
    if (job === 0) {
      // Successful host save, then confirmation failure: success counted
      // once, worker blocked from the next job.
      completed++;
      return false;
    }
    completed++;
    return true;
  });
  assert.equal(completed, 1);
  assert.deepEqual(processed, [0]);
}

// --- A healthy worker keeps pulling jobs a blocked worker never reaches ---
{
  const total = 4;
  const processed = [];
  const queue = createWorkerQueue(total, () => false);
  await Promise.all([
    runQueuedWorker(0, queue, async (_worker, _job) => {
      // Blocked after its first stored photo.
      return false;
    }),
    runQueuedWorker(1, queue, async (_worker, job) => {
      processed.push(job);
      return true;
    }),
  ]);
  assert.equal(processed.length, 3);
  assert.deepEqual(processed, [1, 2, 3]);
}

console.log("Benchmark export outcome checks passed");
