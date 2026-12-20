import assert from "node:assert/strict";
import {
  createWorkerQueue,
  preparedProjectWorkers,
  openWithRecovery,
  runQueuedWorker,
  runWithWorkerRecovery,
} from "../src/features/project-macros/workerQueue.ts";
import { timingSummary } from "../src/features/benchmark/benchmarkStats.ts";
import { isProjectRuntimeLoss } from "../src/features/project-macros/projectExportRecovery.ts";

const jobs = [];
{
  const ready = preparedProjectWorkers(
    [0, 1, 2],
    [
      "worker_id=0 user_id=0 display_id=42 preparation stage=session cleanup: blocked",
      "worker_id=1 user_id=10 display_id=44 created=true",
      "worker_id=2 user_id=11 display_id=45 created=false",
    ]
  );
  assert.deepEqual(ready, [1, 2]);
  const assigned = [];
  const partialQueue = createWorkerQueue(6, () => false);
  await Promise.all(
    ready.map((worker) =>
      partialQueue(worker, async (id, index) => {
        assigned.push([id, index]);
        return true;
      })
    )
  );
  assert.equal(assigned.length, 6);
  assert.deepEqual([...new Set(assigned.map(([id]) => id))], [1, 2]);
}

{
  let aborted = false;
  const persisted = [];
  const result = await runWithWorkerRecovery(
    async () => {
      aborted = true;
      persisted.push("in-flight export");
      return true;
    },
    async () => assert.fail("export must not retry"),
    () => false,
    () => aborted
  );
  assert.equal(result.status, "cancelled");
  assert.equal(persisted.length, 1);
}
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
// One cold recovery and one full photo retry can succeed.
let retryAttempts = 0;
const retryRecoveries = [];
const retryResult = await runWithWorkerRecovery(
  async () => {
    retryAttempts++;
    if (retryAttempts === 1) throw new Error("replay failed");
    return "saved";
  },
  async (resetRecovery) => {
    retryRecoveries.push(resetRecovery);
  },
  () => true,
  () => false
);
assert.equal(retryResult.status, "success");
assert.equal(retryResult.value, "saved");
assert.equal(retryAttempts, 2);
assert.deepEqual(retryRecoveries, [false]);

// A repeated failure is reported once and restores only the session for the
// next queued photo; it does not retry the failed photo again.
let repeatedAttempts = 0;
const repeatedRecoveries = [];
const repeatedResult = await runWithWorkerRecovery(
  async () => {
    repeatedAttempts++;
    throw new Error(`failure-${repeatedAttempts}`);
  },
  async (resetRecovery) => {
    repeatedRecoveries.push(resetRecovery);
  },
  () => true,
  () => false
);
assert.equal(repeatedResult.status, "failed");
assert.equal(repeatedResult.workerRetired, false);
assert.equal(repeatedResult.photoError.message, "failure-2");
assert.equal(repeatedAttempts, 2);
assert.deepEqual(repeatedRecoveries, [false, true]);

// Recovery failure retires the affected worker, including a failure while
// restoring the session after a repeated photo failure.
let recoveryAttempts = 0;
const recoveryResult = await runWithWorkerRecovery(
  async () => {
    recoveryAttempts++;
    throw new Error("open failed");
  },
  async () => {
    throw new Error("recovery failed");
  },
  () => true,
  () => false
);
assert.equal(recoveryResult.status, "failed");
assert.equal(recoveryResult.workerRetired, true);
assert.equal(recoveryAttempts, 1);
assert.equal(recoveryResult.photoError.message, "open failed");
assert.equal(recoveryResult.error.message, "recovery failed");

let postRetryAttempts = 0;
const postRetryRecoveries = [];
const postRetryResult = await runWithWorkerRecovery(
  async () => {
    postRetryAttempts++;
    throw new Error("replay failed again");
  },
  async (resetRecovery) => {
    postRetryRecoveries.push(resetRecovery);
    if (resetRecovery) throw new Error("post-retry recovery failed");
  },
  () => true,
  () => false
);
assert.equal(postRetryResult.status, "failed");
assert.equal(postRetryResult.workerRetired, true);
assert.equal(postRetryAttempts, 2);
assert.deepEqual(postRetryRecoveries, [false, true]);

// Shared Android runtime loss is never recovered or retried by a worker.
let runtimeAttempts = 0;
let runtimeRecoveries = 0;
const runtimeResult = await runWithWorkerRecovery(
  async () => {
    runtimeAttempts++;
    throw new Error("Meitu Android runtime lost: socket closed");
  },
  async () => {
    runtimeRecoveries++;
  },
  (error) => !error.message.includes("Meitu Android runtime lost:"),
  () => false
);
assert.equal(runtimeResult.status, "failed");
assert.equal(runtimeResult.workerRetired, true);
assert.equal(runtimeAttempts, 1);
assert.equal(runtimeRecoveries, 0);

// Cancellation during recovery prevents the retry and any later photo work.
let cancelAttempts = 0;
let cancelRecoveries = 0;
let cancelledDuringRecovery = false;
const cancelResult = await runWithWorkerRecovery(
  async () => {
    cancelAttempts++;
    throw new Error("replay failed");
  },
  async () => {
    cancelRecoveries++;
    cancelledDuringRecovery = true;
  },
  () => true,
  () => cancelledDuringRecovery
);
assert.equal(cancelResult.status, "cancelled");
assert.equal(cancelAttempts, 1);
assert.equal(cancelRecoveries, 1);

// A retired worker does not consume photos assigned to a healthy worker.
const photoIds = ["photo-a", "photo-b", "photo-c", "photo-d"];
const isolatedQueue = createWorkerQueue(photoIds.length, () => false);
const isolatedProcessed = [];
await Promise.all(
  [0, 1].map((worker) =>
    runQueuedWorker(worker, isolatedQueue, async (_id, job) => {
      const photoId = photoIds[job];
      const result = await runWithWorkerRecovery(
        async () => {
          if (worker === 0 && job === 0) throw new Error("open failed");
          isolatedProcessed.push([worker, photoId]);
          return true;
        },
        async () => {
          throw new Error("recovery failed");
        },
        () => true,
        () => false
      );
      return result.status === "success" ? result.value : !result.workerRetired;
    })
  )
);
assert.deepEqual(isolatedProcessed.map(([, photoId]) => photoId).sort(), [
  "photo-b",
  "photo-c",
  "photo-d",
]);
assert.equal(new Set(isolatedProcessed.map(([, photoId]) => photoId)).size, 3);
assert.ok(isolatedProcessed.every(([worker]) => worker === 1));

// Integration: a replay runtime loss is a shared stop, not a worker-local
// retry. The healthy worker's in-flight photo may finish, but no queued photo
// may be dispatched after the shared failure.
{
  const replayPhotoIds = ["replay-a", "replay-b", "replay-c", "replay-d"];
  let runtimeFailed = false;
  let notifyRuntimeLoss;
  const runtimeObserved = new Promise((resolve) => {
    notifyRuntimeLoss = resolve;
  });
  const replayQueue = createWorkerQueue(replayPhotoIds.length, () => runtimeFailed);
  const processed = [];
  const processPhoto = async (worker, job) => {
    const photoId = replayPhotoIds[job];
    const result = await runWithWorkerRecovery(
      async () => {
        if (worker === 0 && job === 0) {
          throw new Error("Meitu Android runtime lost: replay failed");
        }
        await runtimeObserved;
        processed.push([worker, photoId]);
        return true;
      },
      async () => {
        throw new Error("recovery must not run for shared runtime loss");
      },
      (error) => !isProjectRuntimeLoss(error),
      () => runtimeFailed
    );
    if (result.status === "failed") {
      if (isProjectRuntimeLoss(result.photoError) || isProjectRuntimeLoss(result.error)) {
        runtimeFailed = true;
        notifyRuntimeLoss();
      }
      return false;
    }
    if (result.status === "cancelled") return false;
    return result.value && !runtimeFailed;
  };
  await Promise.all([0, 1].map((worker) => runQueuedWorker(worker, replayQueue, processPhoto)));
  assert.equal(runtimeFailed, true);
  assert.deepEqual(processed, [[1, "replay-b"]]);
}

// A recovery-side runtime loss is shared too, independently of the photo's
// export outcome.
{
  const result = await runWithWorkerRecovery(
    async () => {
      throw new Error("confirmation failed");
    },
    async () => {
      throw new Error("Meitu Android runtime lost: recovery failed");
    },
    () => true,
    () => false
  );
  assert.equal(result.status, "failed");
  assert.equal(isProjectRuntimeLoss(result.photoError), false);
  assert.equal(isProjectRuntimeLoss(result.error), true);
}

assert.equal(timingSummary([10, 30, 20]), "10/20/30");
assert.equal(timingSummary([]), "unavailable");
console.log("Worker queue checks passed");
