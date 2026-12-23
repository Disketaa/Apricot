import assert from "node:assert/strict";
import { registerHooks } from "node:module";

import {
  nextPrefetchJob,
  prefetchJobs,
  prefetchSummary,
  uniquePrefetchResultStep,
} from "../src/features/project-macros/prefetchPipeline.ts";

const ops = { recoverPhoto: () => assert.fail("Unexpected ordinary worker recovery") };
const exports = {
  cancelMeituReplay: (options) => ops.cancel(options),
  cleanupMeituProjectStorage: async () => [],
  confirmMeituProjectExport: (worker, _hostStored, path) => ops.confirm(worker, path),
  finishAndroidAnimationBatch: () => ops.finishAnimation(),
  finishMeituProjectBatch: (worker) => ops.finish(worker),
  applyMeituTemplate: (...args) => ops.inspect(...args),
  applyProjectMeituTemplate: (...args) => ops.applyProject(...args),
  MAX_MEITU_WORKERS: 8,
  notifyProcessingTerminal: (outcome) => ops.notify(outcome),
  openMeituBenchmarkPhoto: (...args) => ops.openDistinct(...args),
  prepareMeituProjectBatch: (...args) => ops.prepare(...args),
  recoverMeituProjectRuntime: (runId, path, proof) => ops.recoverRuntime(runId, path, proof),
  releaseMeituBenchmarkInputs: (...args) => ops.releaseDistinct(...args),
  reserveAndroidAnimationBatch: async () => {},
  replayMeituMacro: (...args) => ops.replay(...args),
  saveMeituPhoto: (project, worker) => ops.save(project, worker),
  saveProjectDiagnostic: (value) => ops.saveDiagnostic(value),
  saveProjectResult: (...args) => ops.saveProject(...args),
  startBenchmarkTelemetry: async () => {},
  stopBenchmarkTelemetry: async () => {
    throw new Error("No telemetry in this test");
  },
  storeBenchmarkExport: (...args) => ops.store(...args),
};
const mockKey = Symbol.for("apricot.test.templateBenchmark");
globalThis[mockKey] = {
  tauri: exports,
  store: { useEditorStore: { getState: () => ops.getStore() } },
  opening: {
    openProjectPhotoWithRecovery: (...args) => ops.open(...args),
    recoverProjectPhotoSession: (...args) => ops.recoverPhoto(...args),
  },
  appearance: { resolveMacroAppearance: () => undefined, MACRO_ICONS: {} },
};
const mocks = new Map([
  ["@shared/lib/tauri", "tauri"],
  ["@/store/useEditorStore", "store"],
  ["@features/project-macros/openProjectPhotoWithRecovery", "opening"],
  ["./openProjectPhotoWithRecovery", "opening"],
  ["@features/macro-appearance/macroAppearance", "appearance"],
]);
const hooks = registerHooks({
  resolve(specifier, context, nextResolve) {
    const moduleName = mocks.get(specifier);
    if (moduleName) {
      const bindings = Object.keys(globalThis[mockKey][moduleName]).join(", ");
      const source = `export const { ${bindings} } = globalThis[Symbol.for("apricot.test.templateBenchmark")].${moduleName};`;
      return { url: `data:text/javascript,${encodeURIComponent(source)}`, shortCircuit: true };
    }
    if (specifier === "@shared/tokens/studioAccent") {
      return nextResolve(
        new URL("../src/shared/tokens/studioAccent.ts", import.meta.url).href,
        context
      );
    }
    if (specifier.startsWith("@features/")) {
      const url = new URL(
        `../src/features/${specifier.slice("@features/".length)}.ts`,
        import.meta.url
      );
      return nextResolve(url.href, context);
    }
    if (
      specifier.startsWith("./") &&
      !specifier.slice(2).includes(".") &&
      context.parentURL?.includes("/src/features/project-macros/")
    ) {
      return nextResolve(specifier + ".ts", context);
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    const result = nextLoad(url, context);
    if (!url.endsWith("/runProjectScenarios.ts")) return result;
    return {
      ...result,
      source: "import.meta.env = { DEV: false };\n" + Buffer.from(result.source).toString("utf8"),
    };
  },
});
const { runBenchmark } = await import("../src/features/benchmark/runBenchmark.ts");
const { runProjectScenarios, runProjectTemplates } =
  await import("../src/features/project-macros/runProjectScenarios.ts");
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
const restoredWorker = {
  messages: ["worker_id=0 user_id=0 display_id=18 created=true"],
  reconciledHostPath: null,
  retrySafeAfterSave: false,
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
    applyProject: async () => assert.fail("Unexpected native Projects template"),
    replay: async () => assert.fail("Unexpected macro replay"),
    prepare: async () => [],
    save: async (_project, worker) => ({ processedPath: `device-${worker}.jpg`, logs: [] }),
    store: async (_path, _runId, _worker, job) => `host-${job}.jpg`,
    confirm: async () => {},
    cancel: async () => {},
    notify: async () => {},
    getStore: () => ({ setProcessing() {}, addLog() {} }),
    saveDiagnostic: async () => {},
    saveProject: async () => assert.fail("Unexpected Projects save"),
    recoverRuntime: async () => assert.fail("Unexpected runtime recovery"),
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
    throw new Error("Meitu Android runtime lost: confirmation unavailable");
  };
  ops.recoverRuntime = async (_runId, hostPath) => {
    assert.equal(hostPath, "host-1.jpg");
    return { ...restoredWorker, reconciledHostPath: "unrelated.jpg" };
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

reset();
{
  const attempted = [];
  const stored = [];
  const recovery = [];
  ops.inspect = async (_name, runId, _worker, job) => {
    attempted.push(job);
    if (job === 4 && attempted.length === 4) {
      recovery.push(runId);
      throw new Error("Meitu Android runtime lost: hierarchy transport offline");
    }
    return verifiedTemplate;
  };
  ops.store = async (_path, _runId, _worker, job) => {
    stored.push(job);
    return "host.jpg";
  };
  ops.recoverRuntime = async (id) => {
    assert.equal(id, recovery[0]);
    assert.deepEqual(stored, [1, 2, 3]);
    return restoredWorker;
  };
  const result = await run(nativeTarget, 6, undefined, 1);
  assert.deepEqual(attempted, [1, 2, 3, 4, 4, 5, 6]);
  assert.deepEqual(stored, [1, 2, 3, 4, 5, 6]);
  assert.equal(result.confirmedExports, 6);
  assert.deepEqual(result.failures, []);
}

reset();
{
  let recovered = 0;
  let applied = 0;
  ops.inspect = async () => {
    applied++;
    throw new Error("Meitu Android runtime lost: interruption");
  };
  ops.recoverRuntime = async () => {
    recovered++;
    return restoredWorker;
  };
  const result = await run(nativeTarget, 2, undefined, 1);
  assert.equal(recovered, 3);
  assert.equal(applied, 4);
  assert.equal(result.confirmedExports, 0);
  assert.equal(result.failures.length, 1);
}

reset();
{
  let saveAttempts = 0;
  ops.inspect = async () => verifiedTemplate;
  ops.save = async () => {
    saveAttempts++;
    throw new Error("Meitu Android runtime lost: unknown Save outcome");
  };
  ops.recoverRuntime = async (_runId, hostPath, requireNoExportProof) => {
    assert.equal(hostPath, undefined);
    assert.equal(requireNoExportProof, true);
    throw new Error("[WSA recovery] export journal: found unowned new media");
  };
  const result = await run(nativeTarget, 2, undefined, 1);
  assert.equal(saveAttempts, 1, "Never repeat an ambiguous Save");
  assert.equal(result.completed, 0);
  assert.equal(result.failures.length, 1);
}

reset();
{
  const controller = new AbortController();
  let activeRun;
  let endRecovery;
  ops.inspect = async () => {
    throw new Error("Meitu Android runtime lost: interruption");
  };
  ops.recoverRuntime = async (runId) => {
    activeRun = runId;
    return new Promise((_resolve, reject) => {
      endRecovery = reject;
    });
  };
  ops.cancel = async ({ runId }) => {
    assert.equal(runId, activeRun);
    endRecovery(new Error("Recovery cancelled"));
  };
  const pending = runBenchmark(nativeTarget, ["a.jpg"], 1, 2, controller.signal, () => {});
  await tick();
  assert.ok(activeRun);
  controller.abort();
  const result = await pending;
  assert.equal(result.cancelled, true);
  assert.equal(result.confirmedExports, 0);
  assert.deepEqual(result.failures, []);
}

reset();
{
  const applied = [];
  const stored = [];
  let confirmations = 0;
  ops.inspect = async (_name, _runId, _worker, job) => {
    applied.push(job);
    return verifiedTemplate;
  };
  ops.store = async (_path, _runId, _worker, job) => {
    stored.push(job);
    return "host-" + job + ".jpg";
  };
  ops.confirm = async () => {
    if (++confirmations === 1) throw new Error("Meitu Android runtime lost: confirming export");
  };
  ops.recoverRuntime = async (_runId, hostPath) => {
    assert.equal(hostPath, "host-1.jpg");
    return { ...restoredWorker, reconciledHostPath: hostPath };
  };
  const result = await run(nativeTarget, 2, undefined, 1);
  assert.deepEqual(applied, [1, 2], "Do not repeat a reconciled photo");
  assert.deepEqual(stored, [1, 2]);
  assert.equal(result.confirmedExports, 2);
  assert.deepEqual(result.failures, []);
}

reset();
{
  let recovered = 0;
  let applied = 0;
  ops.inspect = async () => {
    if (++applied === 1) throw new Error("Meitu Android runtime lost: interruption");
    return verifiedTemplate;
  };
  ops.recoverRuntime = async () => {
    recovered++;
    if (recovered < 3) throw new Error("[WSA recovery] reconnect: ADB not ready");
    return restoredWorker;
  };
  const result = await run(nativeTarget, 1, undefined, 1);
  assert.equal(recovered, 3);
  assert.equal(result.confirmedExports, 1);
  assert.deepEqual(result.failures, []);
}

for (const proof of [true, false, undefined]) {
  reset();
  let saveAttempts = 0;
  let storeAttempts = 0;
  ops.inspect = async () => verifiedTemplate;
  ops.save = async () => {
    if (++saveAttempts === 1) throw new Error("Meitu Android runtime lost: interrupted Save");
    return { processedPath: "android.jpg", logs: [] };
  };
  ops.store = async () => {
    storeAttempts++;
    return "host.jpg";
  };
  ops.recoverRuntime = async (_runId, hostPath, requireNoExportProof) => {
    assert.equal(hostPath, undefined);
    assert.equal(requireNoExportProof, true);
    return { ...restoredWorker, retrySafeAfterSave: proof };
  };
  const result = await run(nativeTarget, 1, undefined, 1);
  assert.equal(saveAttempts, proof === true ? 2 : 1);
  assert.equal(storeAttempts, proof === true ? 1 : 0);
  assert.equal(result.confirmedExports, proof === true ? 1 : 0);
  assert.equal(result.failures.length, proof === true ? 0 : 1);
}

reset();
{
  let stores = 0;
  let recoveryCalls = 0;
  ops.inspect = async () => verifiedTemplate;
  ops.store = async () => {
    stores++;
    throw new Error("Meitu Android runtime lost: uncertain local store");
  };
  ops.recoverRuntime = async () => {
    recoveryCalls++;
    return { ...restoredWorker, retrySafeAfterSave: true };
  };
  const result = await run(nativeTarget, 1, undefined, 1);
  assert.equal(stores, 1);
  assert.equal(recoveryCalls, 0, "Never use Android Save proof to retry an uncertain host store");
  assert.equal(result.confirmedExports, 0);
  assert.equal(result.failures.length, 1);
}

function setupProject() {
  reset();
  const sources = ["original-1.jpg", "original-2.jpg", "original-3.jpg"];
  const photos = sources.map((path) => ({ id: path, path, name: path }));
  const project = { id: "project", name: "Recovery fixture", photos };
  const state = {
    project,
    photos,
    selectedPhotoIds: sources,
    recipes: { [sources[0]]: { macroChain: [scenarioTarget.scenario] } },
    assignMacroChain: () => true,
    setProgress() {},
    setProcessing() {},
    setViewMode() {},
    syncProjectPhotos() {},
    addLog() {},
  };
  const opened = [];
  const saved = [];
  const notifications = [];
  ops.getStore = () => state;
  ops.prepare = async () => restoredWorker.messages;
  ops.open = async (path) => {
    opened.push(path);
    return { readinessMs: null, logs: [] };
  };
  ops.replay = async () => {};
  ops.saveProject = async (_projectId, id) => {
    saved.push(id);
    return { photos: [{ id, processedPath: "host-" + id }] };
  };
  ops.notify = async (outcome) => notifications.push(outcome);
  return {
    sources,
    opened,
    saved,
    notifications,
    runProject: () => runProjectScenarios(sources[0], 1, new AbortController().signal, () => {}),
  };
}

{
  const { sources, opened, saved, notifications, runProject } = setupProject();
  let failures = 0;
  let recoveries = 0;
  ops.replay = async () => {
    if (opened.at(-1) === sources[1] && failures++ < 2)
      throw new Error("Meitu Android runtime lost: replay interrupted");
  };
  ops.recoverRuntime = async (_runId, hostPath) => {
    assert.equal(hostPath, undefined);
    recoveries++;
    return restoredWorker;
  };
  const result = await runProject();
  assert.equal(recoveries, 2);
  assert.deepEqual(opened, [sources[0], sources[1], sources[1], sources[1], sources[2]]);
  assert.deepEqual(saved, sources);
  assert.deepEqual(result.failures, []);
  assert.equal(notifications[0].successful, 3);
}

{
  const { sources, opened, saved, notifications, runProject } = setupProject();
  const firstPath = "host-" + sources[0];
  ops.confirm = async (_worker, hostPath) => {
    if (hostPath === firstPath) throw new Error("Meitu Android runtime lost: confirming export");
  };
  ops.recoverRuntime = async (_runId, hostPath) => {
    assert.equal(hostPath, firstPath);
    return { ...restoredWorker, reconciledHostPath: hostPath };
  };
  const result = await runProject();
  assert.deepEqual(opened, sources);
  assert.deepEqual(saved, sources);
  assert.deepEqual(result.failures, []);
  assert.equal(notifications[0].successful, 3);
}

{
  const { sources, opened, saved, notifications, runProject } = setupProject();
  ops.save = async () => {
    throw new Error("Meitu Android runtime lost: unknown Save outcome");
  };
  ops.recoverRuntime = async (_runId, hostPath, requireNoExportProof) => {
    assert.equal(hostPath, undefined);
    assert.equal(requireNoExportProof, true);
    return restoredWorker;
  };
  const reportError = console.error;
  console.error = () => {};
  try {
    const result = await runProject();
    assert.deepEqual(opened, [sources[0]]);
    assert.deepEqual(saved, []);
    assert.equal(result.failures.length, 1);
    assert.equal(notifications[0].outcome, "critical");
  } finally {
    console.error = reportError;
  }
}

function setupNativeProject(selectionCount = 1) {
  ops.recoverPhoto = () => assert.fail("Unexpected native worker recovery");
  const { sources, opened, saved, notifications } = setupProject();
  const original = sources[0];
  const chain = [
    { id: "milk", meituName: "Молочный тон" },
    { id: "test", meituName: "тест" },
  ];
  const names = chain.map((template) => template.meituName);
  globalThis.localStorage = {
    getItem: (key) =>
      key === "apricot:meitu-template-bindings" ? JSON.stringify([...chain].reverse()) : null,
  };
  const editor = ops.getStore();
  editor.selectedPhotoIds = sources.slice(0, selectionCount);
  editor.recipes[original].templateChain = chain;
  editor.assignMacroChain = () => assert.fail("Do not write legacy macros in native mode");
  editor.assignTemplateChain = (id, entries) => {
    assert.equal(id, original);
    assert.deepEqual(entries, chain);
    return true;
  };
  const editorScopes = [];
  let androidSaves = 0;
  ops.open = async (path, worker, _warm, _signal, _recovered, options) => {
    opened.push(path);
    assert.equal(worker, 0);
    assert.equal(options.prefetchJob, undefined);
    const scope = options.projectTemplate;
    assert.equal(scope.projectId, "project");
    assert.equal(scope.photoId, path);
    assert.deepEqual(scope.templateNames, names);
    editorScopes.push(scope.runId);
    return { readinessMs: null, logs: [] };
  };
  ops.save = async (_project, worker) => {
    assert.equal(worker, 0);
    androidSaves++;
    return { processedPath: "android.jpg", logs: [] };
  };
  return {
    original,
    names,
    opened,
    saved,
    notifications,
    editorScopes,
    sources,
    androidSaves: () => androidSaves,
    runNative: (signal = new AbortController().signal) => runProjectTemplates(original, signal),
  };
}

{
  const { original, names, opened, saved, notifications, editorScopes, androidSaves, runNative } =
    setupNativeProject();
  const applied = [];
  ops.applyProject = async (name, runId, identity) => {
    assert.deepEqual(identity, { projectId: "project", photoId: original });
    assert.equal(runId, editorScopes[0]);
    assert.equal(androidSaves(), 0, "Never export between cards in a photo chain");
    applied.push(name);
    return verifiedTemplate;
  };
  const result = await runNative();
  assert.deepEqual(result.failures, []);
  assert.deepEqual(opened, [original]);
  assert.deepEqual(applied, names);
  assert.deepEqual(saved, [original]);
  assert.equal(androidSaves(), 1);
  assert.equal(notifications[0].successful, 1);
}

{
  const { original, names, opened, saved, notifications, editorScopes, androidSaves, runNative } =
    setupNativeProject();
  const applied = [];
  const recoveryPaths = [];
  ops.applyProject = async (name) => {
    applied.push(name);
    if (applied.length === 2) throw new Error("Meitu Android runtime lost: second native template");
    return verifiedTemplate;
  };
  ops.confirm = async () => {
    throw new Error("Meitu Android runtime lost: native project confirmation");
  };
  ops.recoverRuntime = async (runId, hostPath) => {
    assert.equal(runId, editorScopes[0]);
    recoveryPaths.push(hostPath);
    return { ...restoredWorker, reconciledHostPath: hostPath ?? null };
  };
  const result = await runNative();
  assert.deepEqual(result.failures, []);
  assert.deepEqual(opened, [original, original]);
  assert.equal(editorScopes[0], editorScopes[1]);
  assert.deepEqual(applied, [...names, ...names]);
  assert.deepEqual(saved, [original]);
  assert.equal(androidSaves(), 1);
  assert.deepEqual(recoveryPaths, [undefined, "host-" + original]);
  assert.equal(notifications[0].successful, 1);
}

{
  const { androidSaves, editorScopes, notifications, runNative } = setupNativeProject();
  const controller = new AbortController();
  let resolveApply;
  let cancelCalls = 0;
  ops.applyProject = async () =>
    new Promise((resolve) => {
      resolveApply = resolve;
    });
  ops.cancel = async ({ runId }) => {
    assert.equal(runId, editorScopes[0]);
    cancelCalls++;
    resolveApply({ ...verifiedTemplate, application: null });
  };
  const pending = runNative(controller.signal);
  await tick();
  assert.ok(resolveApply);
  controller.abort();
  const result = await pending;
  assert.equal(cancelCalls, 1);
  assert.equal(result.cancelled, true);
  assert.equal(androidSaves(), 0);
  assert.equal(notifications[0].outcome, "cancelled");
}

{
  const { opened, androidSaves, runNative } = setupNativeProject();
  globalThis.localStorage = { getItem: () => null };
  await assert.rejects(runNative());
  assert.deepEqual(opened, []);
  assert.equal(androidSaves(), 0);
}

{
  const { original, names, opened, editorScopes, saved, androidSaves, runNative } =
    setupNativeProject();
  const applied = [];
  let restarts = 0;
  ops.applyProject = async (name) => {
    applied.push(name);
    if (applied.length === 2)
      throw new Error("[project-template-retry:effect-unconfirmed] delta=0.45");
    return verifiedTemplate;
  };
  ops.recoverPhoto = async (worker, resetRecovery, runId) => {
    assert.equal(worker, 0);
    assert.equal(resetRecovery, false);
    assert.equal(runId, editorScopes[0]);
    assert.equal(androidSaves(), 0);
    restarts++;
    return "old_pid=26000 cold recovery_ms=20";
  };
  const result = await runNative();
  assert.deepEqual(result.failures, []);
  assert.deepEqual(opened, [original, original]);
  assert.deepEqual(applied, [...names, ...names]);
  assert.equal(restarts, 1);
  assert.deepEqual(saved, [original]);
  assert.equal(androidSaves(), 1);
}

{
  const { original, opened, saved, androidSaves, runNative } = setupNativeProject();
  let restarts = 0;
  ops.applyProject = async () => {
    throw new Error("[project-template-retry:empty-catalog] panel still empty");
  };
  ops.recoverPhoto = async () => {
    restarts++;
    return "old_pid=26000";
  };
  const result = await runNative();
  assert.equal(result.failures.length, 1);
  assert.deepEqual(opened, [original, original]);
  assert.equal(restarts, 1, "Do not reset for a third attempt or a next photo");
  assert.deepEqual(saved, []);
  assert.equal(androidSaves(), 0);
}

{
  const { original, opened, androidSaves, runNative } = setupNativeProject();
  const controller = new AbortController();
  ops.applyProject = async () => {
    throw new Error("[project-template-retry:effect-unconfirmed] delta=0.45");
  };
  ops.recoverPhoto = async () => {
    controller.abort();
    return "old_pid=26000";
  };
  const result = await runNative(controller.signal);
  assert.equal(result.cancelled, true);
  assert.deepEqual(opened, [original]);
  assert.equal(androidSaves(), 0);
}

const partialEffect = "[project-template-retry:effect-unconfirmed] delta=0.45";
const emptyCatalog = "[project-template-retry:empty-catalog] panel still empty";
for (const fixture of [
  { second: partialEffect, skip: true },
  { second: emptyCatalog },
  { first: emptyCatalog, second: partialEffect },
  { second: partialEffect, resetFails: true },
  { second: partialEffect, cancelOnReset: true },
  { second: "Meitu Android runtime lost: ambiguous owner" },
  { second: "Meitu: an unconfirmed export remains for recovery" },
]) {
  const { original, sources, opened, saved, notifications, editorScopes, androidSaves, runNative } =
    setupNativeProject(2);
  const controller = new AbortController();
  const attempts = [];
  const recoveries = [];
  const snapshots = [];
  const confirmed = [];
  ops.saveDiagnostic = async (value) => snapshots.push(value.report);
  ops.applyProject = async (_name, _runId, identity) => {
    attempts.push(identity.photoId);
    if (identity.photoId === original)
      throw new Error(attempts.length === 1 ? (fixture.first ?? partialEffect) : fixture.second);
    return verifiedTemplate;
  };
  ops.recoverPhoto = async (worker, resetRecovery, runId) => {
    assert.equal(worker, 0);
    assert.equal(runId, editorScopes[0]);
    assert.equal(androidSaves(), 0, "Never export the rejected photo");
    recoveries.push(resetRecovery);
    if (resetRecovery && fixture.resetFails) throw new Error("Cannot prove editor ownership");
    if (resetRecovery && fixture.cancelOnReset) controller.abort();
    return "worker_id=0 user_id=0 display_id=18 cold recovery_ms=20";
  };
  ops.confirm = async (_worker, path) => confirmed.push(path);
  const fixtureResult = await runNative(controller.signal);
  const resets = fixture.skip || fixture.resetFails || fixture.cancelOnReset;
  assert.deepEqual(recoveries, resets ? [false, true] : [false]);
  assert.deepEqual(opened, fixture.skip ? [original, original, sources[1]] : [original, original]);
  assert.deepEqual(attempts.slice(0, 2), [original, original]);
  assert.equal(attempts.filter((photo) => photo === original).length, 2);
  assert.deepEqual(saved, fixture.skip ? [sources[1]] : []);
  assert.deepEqual(confirmed, fixture.skip ? ["host-" + sources[1]] : []);
  assert.equal(androidSaves(), fixture.skip ? 1 : 0);
  assert.equal(fixtureResult.cancelled, Boolean(fixture.cancelOnReset));
  const report = snapshots.at(-1);
  if (fixture.skip) {
    assert.equal(fixtureResult.saved, 1);
    assert.equal(fixtureResult.failures.length, 1);
    assert.match(report, /Skipped unverified effects: jobs=1/);
    assert.match(report, /Finished: saved=1\/2 errors=1/);
    assert.match(report, /recovery_ok=1 recovery_failed=0/);
    assert.match(report, /local_next_photo_reset=ok/);
    assert.doesNotMatch(report, /Processing stopped:/);
    assert.equal(notifications[0].successful, 1);
    assert.equal(notifications[0].failed, 1);
    assert.equal(notifications[0].outcome, "finished");
  } else {
    assert.doesNotMatch(report, /Skipped unverified effects/);
    assert.equal(notifications[0].outcome, fixture.cancelOnReset ? "cancelled" : "critical");
  }
}

console.log("Benchmark, Projects scenario and native template chain recovery tests passed");
