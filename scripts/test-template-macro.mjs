import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { mock } from "node:test";

const ops = {};
const exports = {
  cancelMeituReplay: async () => {},
  cleanupMeituProjectStorage: async () => [],
  confirmMeituProjectExport: (worker) => ops.confirm(worker),
  finishMeituProjectBatch: async () => {},
  inspectMeituTemplate: (...args) => ops.inspect(...args),
  MAX_MEITU_WORKERS: 8,
  openMeituBenchmarkPhoto: async () => assert.fail("Unexpected distinct input path"),
  prepareMeituProjectBatch: (...args) => ops.prepare(...args),
  releaseMeituBenchmarkInputs: async () => {},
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

console.log("Template macro benchmark tests passed");
