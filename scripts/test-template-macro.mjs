import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { mock } from "node:test";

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
  finishAndroidAnimationBatch: async () => {},
  finishMeituProjectBatch: (worker) => ops.finish(worker),
  inspectMeituTemplate: (...args) => ops.inspect(...args),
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
const mockKey = Symbol.for("apricot.test.templateMacro");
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
      const source = `export const { ${bindings} } = globalThis[Symbol.for("apricot.test.templateMacro")].${moduleName};`;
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
const target = {
  kind: "templateMacro",
  meituName: "Молочный тон",
  scenario: {
    name: "Template",
    width: 374,
    height: 805,
    initialDelayMs: 0,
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
const legacyTarget = { kind: "templateProbe", meituName: target.meituName, apply: true };
const run = (kind = target, photos = 2, reportText, workers = 2) =>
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
  const pending = [];
  ops.replay = (_steps, _width, _height, options) => {
    assert.equal(options.templateResultStep, 1);
    return new Promise((resolve) => pending.push(resolve));
  };
  let report;
  let time = 0;
  const clock = mock.method(performance, "now", () => ++time);
  try {
    const result = run(target, 2, (value) => {
      report = value;
    });
    await tick();
    assert.equal(pending.length, 2, "Both macros must reach replay before either can finish");
    pending.forEach((resolve) => resolve());
    assert.equal((await result).completed, 2);
    assert.match(report, /Max cross-worker application overlap: [1-9]\d* ms/);
  } finally {
    clock.mock.restore();
  }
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
  const result = run(legacyTarget);
  await tick();
  assert.equal(pending.length, 1);
  pending[0]();
  await tick();
  assert.equal(pending.length, 2);
  pending[1]();
  assert.equal((await result).completed, 2);
}

reset();
{
  const invalid = structuredClone(target);
  invalid.scenario.steps[1].wait.mode = "change";
  await assert.rejects(run(invalid), /До результата/);
  ops.replay = async () => {
    throw new Error("область не изменилась");
  };
  let exportsAttempted = 0;
  ops.save = async () => {
    exportsAttempted++;
    throw new Error("Unexpected export");
  };
  const result = await run(target, 1, undefined, 1);
  assert.equal(result.completed, 0);
  assert.equal(exportsAttempted, 0);
  assert.match(result.failures[0], /область не изменилась/);
}

reset();
{
  let preparations = 0;
  const stored = [];
  let rejectReplay;
  ops.prepare = async () => {
    preparations++;
    return [];
  };
  ops.replay = async (_steps, _width, _height, { projectWorker }) => {
    if (preparations === 1 && projectWorker === 1) {
      await new Promise((_resolve, reject) => {
        rejectReplay = reject;
      });
    }
  };
  ops.store = async (_path, _runId, _worker, job) => {
    stored.push(job);
    return `host-${job}.jpg`;
  };
  ops.confirm = async (worker) => {
    if (preparations === 1 && worker === 0) {
      const error = new Error("Meitu Android runtime lost: test");
      rejectReplay(error);
      throw error;
    }
  };
  const result = await run(target, 3);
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

  const macro = { steps: target.scenario.steps };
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
  ops.replay = async (_steps, _width, _height, options) => {
    next = options.prefetchNext;
    assert.equal(options.templateResultStep, 1, "Keep existing template verification");
    assert.equal(options.prefetchResultStep, next ? 1 : undefined);
  };
  const result = await run(
    target,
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
  ops.inspect = async (_name, runId, _apply, _worker, jobId, _progress, prefetchNext) => {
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
  assert.equal((await run({ ...legacyTarget, distinct }, 4, undefined, 1)).completed, 4);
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
  ops.inspect = async (_name, _runId, _apply, _worker, _job, _progress, prefetchNext) => {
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
    legacyTarget,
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

console.log("Template macro and prefetch benchmark tests passed");
