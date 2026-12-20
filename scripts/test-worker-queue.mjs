import assert from "node:assert/strict";
import {
  createWorkerQueue,
  openWithRecovery,
  runQueuedWorker,
} from "../src/features/project-macros/workerQueue.ts";
import { timingSummary } from "../src/features/benchmark/benchmarkStats.ts";

const jobs = [];
const queue = createWorkerQueue(9, () => false);
await Promise.all(
  [0, 1, 2].map((worker) =>
    queue(worker, async (id, job) => {
      jobs.push([id, job]);
      await Promise.resolve();
      return true;
    })
  )
);
assert.deepEqual(
  jobs.map(([, job]) => job).sort((a, b) => a - b),
  [0, 1, 2, 3, 4, 5, 6, 7, 8]
);
assert.equal(new Set(jobs.map(([worker]) => worker)).size, 3);

const partial = [];
const failureQueue = createWorkerQueue(6, () => false);
await Promise.all(
  [0, 1].map((worker) =>
    failureQueue(worker, async (id, job) => {
      partial.push([id, job]);
      await Promise.resolve();
      return id !== 0;
    })
  )
);
assert.equal(partial.filter(([worker]) => worker === 0).length, 1);
assert.equal(partial.length, 6);

let cancelled = false;
const cancelledJobs = [];
const cancelQueue = createWorkerQueue(9, () => cancelled);
await cancelQueue(0, async (_, job) => {
  cancelledJobs.push(job);
  cancelled = true;
  return true;
});
assert.deepEqual(cancelledJobs, [0]);
let release;
const gate = new Promise((resolve) => {
  release = resolve;
});
const pendingTeardown = [];
const cleanupQueue = createWorkerQueue(2, () => false);
const process = async (worker) => {
  if (worker === 1) await gate;
  return false;
};
const first = runQueuedWorker(0, cleanupQueue, process);
const second = runQueuedWorker(1, cleanupQueue, process);
await first;
assert.deepEqual(pendingTeardown, []);
release();
await second;
assert.deepEqual(pendingTeardown, []);
let attempts = 0;
let recoveries = 0;
const opened = await openWithRecovery(
  async () => {
    if (++attempts === 1) throw new Error("open failed");
    return "ready";
  },
  async () => {
    recoveries++;
    return "restarted";
  },
  () => true,
  () => false,
  () => {}
);
assert.equal(opened, "ready");
assert.equal(attempts, 2);
assert.equal(recoveries, 1);
attempts = 0;
await assert.rejects(
  () =>
    openWithRecovery(
      async () => {
        attempts++;
        throw new Error("open failed");
      },
      async () => "restarted",
      () => true,
      () => false,
      () => {}
    ),
  /open failed/
);
assert.equal(attempts, 2);
await assert.rejects(
  () =>
    openWithRecovery(
      async () => {
        throw new Error("open failed");
      },
      async () => {
        throw new Error("must not recover");
      },
      () => true,
      () => true,
      () => {}
    ),
  /open failed/
);
assert.equal(timingSummary([10, 30, 20]), "10/20/30");
assert.equal(timingSummary([]), "unavailable");
console.log("Worker queue checks passed");
