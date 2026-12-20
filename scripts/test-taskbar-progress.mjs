import assert from "node:assert/strict";
import { createActivityRegistry } from "../src/shared/lib/activityRegistry.ts";
import {
  aggregateTaskbarProgress,
  editorTaskbarActivities,
} from "../src/shared/lib/taskbarProgress.ts";
import {
  applyActivityUpdates,
  startEditorTaskbarBridge,
  startTaskbarProgressController,
} from "../src/shared/lib/taskbarProgressController.ts";

// idle
assert.deepEqual(aggregateTaskbarProgress([]), { status: "none" });

// determinate
assert.deepEqual(aggregateTaskbarProgress([{ progress: 0.25 }, { progress: 0.75 }]), {
  status: "normal",
  percent: 50,
});

// indeterminate
assert.deepEqual(aggregateTaskbarProgress([{ progress: null }]), { status: "indeterminate" });
assert.deepEqual(aggregateTaskbarProgress([{ progress: 0.5 }, { progress: null }]), {
  status: "indeterminate",
});

// registry: concurrent operations must not prematurely clear
const registry = createActivityRegistry();
const updates = [];
const unsubscribe = registry.subscribe(() => updates.push(registry.snapshot().length));
registry.register("a", null);
registry.register("b", null);
registry.unregister("a");
assert.equal(registry.snapshot().length, 1);
registry.unregister("b");
assert.equal(registry.snapshot().length, 0);
unsubscribe();
const updatesAfterUnsub = updates.length;
registry.register("c");
assert.equal(updates.length, updatesAfterUnsub, "listener must be removed");
registry.unregister("c");

// controller: no redundant IPC for identical states
const progressBarCalls = [];
let controller = startTaskbarProgressController(registry, async (state) => {
  progressBarCalls.push(state);
});
registry.register("op", null); // indeterminate
registry.register("op", null); // duplicate, no IPC
await new Promise((r) => setTimeout(r, 0));
registry.update("op", 0.5); // normal 50
await new Promise((r) => setTimeout(r, 0));
registry.update("op", 0.5); // duplicate, no IPC
await new Promise((r) => setTimeout(r, 0));
registry.unregister("op"); // none
await new Promise((r) => setTimeout(r, 0));
assert.deepEqual(
  progressBarCalls.map((s) => (s === null ? "none" : s.status)),
  ["indeterminate", "normal", "none"]
);
const fifty = progressBarCalls.find((s) => s.status === "normal");
assert.equal(fifty.progress, 50);
await controller.stop();

// controller: rapid changes while a call is in flight collapse to the latest state
const collapsed = [];
let release;
const gate = new Promise((resolve) => {
  release = resolve;
});
registry.register("x", 0.1);
controller = startTaskbarProgressController(registry, async (state) => {
  collapsed.push(state);
  await gate;
});
registry.update("x", 0.2);
registry.update("x", 0.3);
release();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.deepEqual(
  collapsed.map((s) => s.status),
  ["normal", "normal"],
  "each distinct state applies exactly once, intermediates collapse"
);
assert.equal(collapsed[1].progress, 30);
await controller.stop();

// controller: A → B → A while in flight collapses back to the applied state
const abaRegistry = createActivityRegistry();
const aba = [];
let releaseAba;
const gateAba = new Promise((resolve) => {
  releaseAba = resolve;
});
abaRegistry.register("aba", 0.1);
controller = startTaskbarProgressController(abaRegistry, async (state) => {
  aba.push(state.progress);
  await gateAba;
});
await new Promise((r) => setTimeout(r, 0));
abaRegistry.update("aba", 0.5);
abaRegistry.update("aba", 0.1);
releaseAba();
await new Promise((r) => setTimeout(r, 0));
assert.equal(aba.length, 1, "A → B → A during in-flight IPC must not dispatch again");
assert.equal(aba[0], 10);
await controller.stop();

// controller: stop waits for the in-flight IPC before clearing
const stopCalls = [];
let releaseStop;
const gateStop = new Promise((resolve) => {
  releaseStop = resolve;
});
const stopRegistry = createActivityRegistry();
stopRegistry.register("s", 0.1);
controller = startTaskbarProgressController(stopRegistry, async (state) => {
  stopCalls.push(state === null ? "clear" : state.progress);
  if (state !== null) await gateStop;
});
const stopped = controller.stop();
releaseStop();
await stopped;
await new Promise((r) => setTimeout(r, 0));
assert.deepEqual(stopCalls, [10, "clear"], "stop must clear only after in-flight IPC settles");

// controller: a failed IPC call must not suppress subsequent updates
const failCalls = [];
let failFirst = true;
const failRegistry = createActivityRegistry();
failRegistry.register("f", 0.1);
controller = startTaskbarProgressController(failRegistry, async (state) => {
  failCalls.push(state.progress);
  if (failFirst) {
    failFirst = false;
    throw new Error("ipc down");
  }
});
await new Promise((r) => setTimeout(r, 0));
failRegistry.update("f", 0.2);
await new Promise((r) => setTimeout(r, 0));
assert.deepEqual(failCalls, [10, 20], "failed IPC must not permanently suppress updates");
await controller.stop();
const base = {
  isProcessing: false,
  batchProgress: null,
  progress: null,
  isUpdatingPhotos: false,
  pendingImportCount: 0,
};

assert.deepEqual(
  editorTaskbarActivities({ ...base, isProcessing: true, batchProgress: { current: 2, total: 8 } }),
  [
    { id: "meitu-processing", present: true, progress: 0.25 },
    { id: "photo-update", present: false, progress: null },
    { id: "photo-import", present: false, progress: null },
  ]
);
assert.deepEqual(
  editorTaskbarActivities({
    ...base,
    isProcessing: true,
    progress: { stage: "edit", percent: 40, etaSeconds: 1, determinate: true },
  })[0],
  { id: "meitu-processing", present: true, progress: 0.4 }
);
assert.deepEqual(editorTaskbarActivities({ ...base, isProcessing: true })[0], {
  id: "meitu-processing",
  present: true,
  progress: null,
});

// bridge: applies updates to a registry from store subscriptions
const bridgeRegistry = createActivityRegistry();
let listener = null;
const fakeStore = {
  getState: () => ({ ...base, isProcessing: true, batchProgress: { current: 1, total: 4 } }),
  subscribe: (fn) => {
    listener = fn;
    return () => {
      listener = null;
    };
  },
};
const stopBridge = startEditorTaskbarBridge(bridgeRegistry, fakeStore);
assert.deepEqual(bridgeRegistry.snapshot(), [{ id: "meitu-processing", progress: 0.25 }]);
// concurrent: photo update stays active while processing clears
listener({ ...base, isUpdatingPhotos: true });
assert.deepEqual(bridgeRegistry.snapshot(), [{ id: "photo-update", progress: null }]);
listener({ ...base, pendingImportCount: 3 });
assert.deepEqual(bridgeRegistry.snapshot(), [{ id: "photo-import", progress: null }]);
listener({ ...base });
assert.deepEqual(bridgeRegistry.snapshot(), []);
assert.equal(typeof listener, "function", "unsubscribe not called yet");
stopBridge();
assert.equal(listener, null, "bridge unsubscribes from the store");

// applyActivityUpdates registers and unregisters
const reg = createActivityRegistry();
applyActivityUpdates(reg, [
  { id: "a", present: true, progress: 0.5 },
  { id: "b", present: true, progress: null },
]);
applyActivityUpdates(reg, [{ id: "a", present: false, progress: null }]);
assert.deepEqual(reg.snapshot(), [{ id: "b", progress: null }]);

console.log("taskbar progress tests passed");
