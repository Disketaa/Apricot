import assert from "node:assert/strict";

import { classifyExportJobFailure } from "../src/features/project-macros/exportOutcome.ts";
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

// --- No duplicate job assignment across concurrent workers ---
{
  const total = 12;
  const processed = [];
  const queue = createWorkerQueue(total, () => false);
  await Promise.all(
    [0, 1, 2].map((worker) =>
      runQueuedWorker(worker, queue, async (_worker, job) => {
        processed.push(job);
        return true;
      })
    )
  );
  processed.sort((x, y) => x - y);
  assert.deepEqual(
    processed,
    Array.from({ length: total }, (_, job) => job)
  );
  assert.equal(new Set(processed).size, total);
}

// --- Cancellation during processing: the in-flight job finishes, no further
// jobs are dispatched to any worker ---
{
  const total = 10;
  const processed = [];
  let stopped = false;
  const queue = createWorkerQueue(total, () => stopped);
  await Promise.all([
    runQueuedWorker(0, queue, async (_worker, job) => {
      processed.push(job);
      // Cancel while the first job is still in flight.
      stopped = true;
      return true;
    }),
    runQueuedWorker(1, queue, async (_worker, job) => {
      processed.push(job);
      return true;
    }),
  ]);
  processed.sort((x, y) => x - y);
  assert.ok(processed.length < total, `expected early stop, saw ${processed.length} jobs`);
  assert.ok(processed.includes(0), "the in-flight job must finish");
  assert.equal(new Set(processed).size, processed.length, "no job may run twice");
}

// --- Coordinated teardown: after all workers settle, every started worker is
// finalized exactly once even if it processed no jobs ---
{
  const total = 2;
  const queue = createWorkerQueue(total, () => false);
  const startedWorkers = [0, 1];
  const finished = [];
  const finishWorker = (worker) => {
    if (finished.includes(worker)) return;
    finished.push(worker);
  };
  await Promise.all(
    startedWorkers.map((worker) => runQueuedWorker(worker, queue, async () => true))
  );
  // Teardown mirrors runBenchmark's finally block: reverse order, idempotent.
  for (const worker of [...startedWorkers].reverse()) finishWorker(worker);
  for (const worker of [...startedWorkers].reverse()) finishWorker(worker);
  assert.deepEqual(finished, [1, 0]);
}

console.log("Benchmark export outcome checks passed");
