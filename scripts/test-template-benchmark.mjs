import assert from "node:assert/strict";
import { registerHooks } from "node:module";

import {
  nextPrefetchJob,
  prefetchJobs,
  prefetchSummary,
  uniquePrefetchResultStep,
} from "../src/features/project-macros/prefetchPipeline.ts";

const ops = {};
const exports = {
  cancelMeituReplay: async () => {},
  cleanupMeituProjectStorage: async () => [],
  confirmMeituProjectExport: (worker) => ops.confirm(worker),
  finishAndroidAnimationBatch: () => ops.finishAnimation(),
  finishMeituProjectBatch: (worker) => ops.finish(worker),
  applyMeituTemplate: (...args) => ops.inspect(...args),
  MAX_MEITU_WORKERS: 8,
  notifyProcessingTerminal: async () => {},
  openMeituBenchmarkPhoto: (...args) => ops.openDistinct(...args),
  prepareMeituProjectBatch: (...args) => ops.prepare(...args),
  releaseMeituBenchmarkInputs: (...args) => ops.releaseDistinct(...args),
  reserveAndroidAnimationBatch: async () => {},
  replayMeituMacro: (...args) => ops.replay(...args),
  saveMeituPhoto: (project, worker) => ops.save(project, worker),
  startBenchmarkTelemetry: async () => {},
  stopBenchmarkTelemetry: async () => {
    throw new Error("No telemetry in this test");
  },
  storeBenchmarkExport: (...args) => ops.store(...args),
};
const mockKey = Symbol.for("apricot.test.templateBenchmark");
globalThis[mockKey] = {
  tauri: exports,
  store: { useEditorStore: { getState: () => ({ setProcessing() {}, addLog() {} }) } },
  opening: { openProjectPhotoWithRecovery: (...args) => ops.open(...args) },
};
const mocks = new Map([
  ["@shared/lib/tauri", "tauri"],
  ["@/store/useEditorStore", "store"],
  ["@features/project-macros/openProjectPhotoWithRecovery", "opening"],
]);
const hooks = registerHooks({
  resolve(specifier, context, nextResolve) {
    const moduleName = mocks.get(specifier);
    if (moduleName) {
      const bindings = Object.keys(globalThis[mockKey][moduleName]).join(", ");
      const source = `export const { ${bindings} } = globalThis[Symbol.for("apricot.test.templateBenchmark")].${moduleName};`;
      return { url: `data:text/javascript,${encodeURIComponent(source)}`, shortCircuit: true };
    }
    if (specifier.startsWith("@features/")) {
      const url = new URL(
        `../src/features/${specifier.slice("@features/".length)}.ts`,
        import.meta.url
      );
      return nextResolve(url.href, context);
    }
    return nextResolve(specifier, context);
  },
});
const { runBenchmark } = await import("../src/features/benchmark/runBenchmark.ts");
hooks.deregister();
delete globalThis[mockKey];

const tick = () => new Promise((resolve) => setImmediate(resolve));
const scenarioTarget = {
  kind: "scenario",
  scenario: {
    name: "Scenario",
    width: 374,
    height: 805,
    steps: [
      { type: "tap", enabled: true, x: 0.1, y: 0.9 },
      {
        type: "tap",
        enabled: true,
        x: 0.5,
        y: 0.9,
        wait: {
          mode: "result",
          fixedMs: 0,
          timeoutMs: 5000,
          stabilityMs: 1500,
          region: { x: 0.2, y: 0.2, width: 0.4, height: 0.4 },
        },
      },
    ],
  },
};
const nativeTarget = { kind: "templateProbe", meituName: "Молочный тон" };
const verifiedTemplate = {
  bounds: [],
  application: { roi: [], meanDelta: 0, baselineMs: 0, markerMs: 0, settledMs: 0 },
};
const run = (kind = nativeTarget, photos = 2, reportText, workers = 2) =>
  runBenchmark(
    kind,
    ["a.jpg"],
    workers,
    photos,
    new AbortController().signal,
    () => {},
    undefined,
    false,
    undefined,
    reportText
  );

function reset() {
  Object.assign(ops, {
    open: async () => ({ readinessMs: null, logs: [] }),
    openDistinct: async () => assert.fail("Unexpected distinct input path"),
    finish: async () => {},
    finishAnimation: async () => {},
    releaseDistinct: async () => {},
    inspect: async () => assert.fail("Unexpected hierarchy probe"),
    replay: async () => assert.fail("Unexpected macro replay"),
    prepare: async () => [],
    save: async (_project, worker) => ({ processedPath: `device-${worker}.jpg`, logs: [] }),
    store: async (_path, _runId, _worker, job) => `host-${job}.jpg`,
    confirm: async () => {},
  });
}

reset();
{
  let replayed = 0;
  ops.replay = async (steps) => {
    assert.equal(steps.length, 2);
    replayed++;
  };
  assert.equal((await run(scenarioTarget, 1, undefined, 1)).completed, 1);
  assert.equal(replayed, 1, "The ordinary scenario runner remains available");
}

reset();
{
  const pending = [];
  ops.inspect = () =>
    new Promise((resolve) =>
      pending.push(() =>
        resolve({
          bounds: [],
          application: { roi: [], meanDelta: 0, baselineMs: 0, markerMs: 0, settledMs: 0 },
        })
      )
    );
  const result = run(nativeTarget);
  await tick();
  assert.equal(pending.length, 1);
  pending[0]();
  await tick();
  assert.equal(pending.length, 2);
  pending[1]();
  const outcome = await result;
  assert.equal(outcome.completed, 2);
  assert.equal(outcome.confirmedExports, 2);
}

reset();
{
  ops.inspect = async () => ({ ...verifiedTemplate, application: null });
  let exportsAttempted = 0;
  ops.save = async () => {
    exportsAttempted++;
    throw new Error("Unexpected export");
  };
  const result = await run(nativeTarget, 1, undefined, 1);
  assert.equal(result.completed, 0);
  assert.equal(exportsAttempted, 0);
  assert.equal(result.failures.length, 1);
}

reset();
{
  ops.inspect = async () => verifiedTemplate;
  ops.confirm = async () => {
    throw new Error("Confirmation unavailable");
  };
  const result = await run(nativeTarget, 1, undefined, 1);
  assert.equal(result.completed, 1);
  assert.equal(result.confirmedExports, 0, "A stored JPEG is not a confirmed export");
}

reset();
{
  let preparations = 0;
  const stored = [];
  ops.prepare = async () => {
    preparations++;
    return [];
  };
  ops.inspect = async (_name, _runId, _worker, job) => {
    if (preparations === 1 && job === 1) {
      throw new Error("Meitu Android runtime lost: test");
    }
    return verifiedTemplate;
  };
  ops.store = async (_path, _runId, _worker, job) => {
    stored.push(job);
    return `host-${job}.jpg`;
  };
  const result = await run(nativeTarget, 3);
  assert.equal(preparations, 2);
  assert.deepEqual(stored.sort(), [1, 2, 3]);
  assert.equal(result.completed, 3);
}

{
  const path = "repeat.jpg";
  const jobs = prefetchJobs("q", [
    { path, photoId: "repeat" },
    { path, photoId: "repeat" },
  ]);
  assert.equal(jobs[0].photoId, jobs[1].photoId);
  assert.notEqual(jobs[0].jobId, jobs[1].jobId);
  assert.equal(nextPrefetchJob(jobs, 0, true), undefined, "Abort closes the next dispatch");
  assert.equal(nextPrefetchJob(jobs, 0, false), jobs[1]);
  assert.equal(nextPrefetchJob(jobs, 1, false), undefined, "Never stage after the last job");

  const macro = { steps: scenarioTarget.scenario.steps };
  assert.deepEqual(uniquePrefetchResultStep([macro]), { scenario: 0, step: 1 });
  assert.equal(uniquePrefetchResultStep([macro, macro]), undefined);
  assert.equal(uniquePrefetchResultStep([{ steps: [macro.steps[1]] }]), undefined);
  assert.equal(uniquePrefetchResultStep([{ steps: [macro.steps[0]] }]), undefined);
}

const readyPrefetch = {
  jobId: 2,
  preparationStarted: true,
  preparationCompleted: true,
  preparationFailed: false,
  preparationMs: 120,
  overlapMs: 95,
  waitForPreparedMs: 5,
  reusedPrepared: true,
  fallbackReason: null,
  invalidated: false,
};
{
  const invalidated = {
    ...readyPrefetch,
    jobId: 3,
    preparationCompleted: false,
    preparationMs: 40,
    overlapMs: 35,
    waitForPreparedMs: 0,
    reusedPrepared: false,
    fallbackReason: "runtime lost",
    invalidated: true,
  };
  const failed = {
    ...invalidated,
    jobId: 4,
    overlapMs: 20,
    waitForPreparedMs: 0,
    preparationFailed: true,
    fallbackReason: "push failed",
    invalidated: false,
  };
  assert.deepEqual(prefetchSummary([readyPrefetch, invalidated, failed], [readyPrefetch, failed]), {
    prepared: 1,
    reused: 1,
    preparationMs: 120,
    waitMs: 3,
    overlapMs: 150,
    fallbacks: 1,
    errors: 1,
  });
}

reset();
{
  const jobs = [];
  let next;
  let report;
  ops.open = async (_path, _worker, _warm, _signal, _onRecovery, { prefetchJob }) => {
    jobs.push(prefetchJob);
    if (jobs.length > 1) assert.deepEqual(prefetchJob, next, "Consume the exact planned identity");
    return { readinessMs: null, logs: [], prefetch: jobs.length > 1 ? readyPrefetch : undefined };
  };
  ops.inspect = async (_name, _runId, _worker, _job, _progress, prefetchNext) => {
    next = prefetchNext;
    return verifiedTemplate;
  };
  const result = await run(
    nativeTarget,
    2,
    (value) => {
      report = value;
    },
    1
  );
  assert.equal(result.completed, 2);
  assert.equal(jobs[0].photoId, jobs[1].photoId);
  assert.equal(jobs[0].jobId, 1);
  assert.equal(jobs[1].jobId, 2);
  assert.equal(next, undefined);
  assert.match(
    report,
    /Prefetch: prepared=1, reused=1, average preparation=120 ms, average wait=5 ms, actual overlap=95 ms/
  );
}

reset();
{
  const distinct = {
    selectionId: "selection",
    inputs: [0, 1, 2, 3].map((id) => ({
      id: `test-${id}`,
      name: `image-${id}.jpg`,
    })),
  };
  let next;
  let finished = false;
  ops.inspect = async (_name, runId, _worker, jobId, _progress, prefetchNext) => {
    next = prefetchNext;
    if (jobId < 4) {
      assert.equal(next.queueId, runId);
      assert.equal(next.benchmarkInput.inputId, distinct.inputs[jobId].id);
    } else {
      assert.equal(next, undefined);
    }
    return {
      bounds: [],
      application: { roi: [], meanDelta: 0, baselineMs: 0, markerMs: 0, settledMs: 0 },
    };
  };
  ops.openDistinct = async (selectionId, runId, inputId, job, prefetchJob) => {
    assert.equal(selectionId, distinct.selectionId);
    assert.deepEqual(prefetchJob.benchmarkInput, { selectionId, runId, inputId, job });
    assert.equal(prefetchJob.photoId, distinct.inputs[job].id);
    if (job > 0) assert.deepEqual(prefetchJob, next);
    return { readinessMs: null, logs: [] };
  };
  ops.finish = async () => {
    finished = true;
  };
  ops.releaseDistinct = async () => assert.equal(finished, true);
  assert.equal((await run({ ...nativeTarget, distinct }, 4, undefined, 1)).completed, 4);
}

reset();
{
  const controller = new AbortController();
  const finished = [];
  let openedJobs = 0;
  let abortDuringApplication;
  ops.open = async () => {
    openedJobs++;
    return { readinessMs: null, logs: [] };
  };
  ops.inspect = async (_name, _runId, _worker, _job, _progress, prefetchNext) => {
    assert.equal(prefetchNext.jobId, 2);
    return new Promise((resolve) => {
      abortDuringApplication = () => {
        controller.abort();
        resolve({ application: null });
      };
    });
  };
  ops.finish = async (worker) => {
    finished.push(worker);
  };
  const pending = runBenchmark(
    nativeTarget,
    ["a.jpg"],
    1,
    2,
    controller.signal,
    () => {},
    undefined,
    false
  );
  await tick();
  abortDuringApplication();
  assert.equal((await pending).cancelled, true);
  assert.equal(openedJobs, 1, "Do not open a prefetched photo after cancellation");
  assert.deepEqual(finished, [0], "Always reach the Rust worker prefetch drain");
}

reset();
{
  const controller = new AbortController();
  ops.prepare = async () => {
    controller.abort();
    return [];
  };
  ops.open = async () => assert.fail("Cancelled before the first photo");
  ops.finishAnimation = async () => {
    throw new Error("Restore unavailable");
  };
  const result = await runBenchmark(
    nativeTarget,
    ["a.jpg"],
    1,
    1,
    controller.signal,
    () => {},
    undefined,
    false
  );
  assert.equal(result.cancelled, true);
  assert.equal(result.confirmedExports, 0);
  assert.equal(
    result.restoreFailed,
    true,
    "Finalization errors survive cancellation in preparation"
  );
}

console.log("Native template, scenario and prefetch benchmark tests passed");
