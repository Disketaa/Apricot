import assert from "node:assert/strict";

import {
  classifyProcessingStage,
  getProcessingBatchView,
  getProcessingPhotoView,
  reduceProcessingProgress,
} from "../src/features/project-macros/processingProgress.ts";

const progress = (stage, percent, etaSeconds = 5, determinate = true) => ({
  stage,
  percent,
  etaSeconds,
  determinate,
});

assert.equal(classifyProcessingStage("Запуск Meitu…"), "preparing");
assert.equal(classifyProcessingStage("Scenario · 1/2"), "processing");
assert.equal(classifyProcessingStage("Восстановление сессии"), "recovering");
assert.equal(classifyProcessingStage("Сохранение результата…"), "exporting");
assert.equal(classifyProcessingStage("Готово"), "completed");
assert.equal(classifyProcessingStage("Ошибка сохранения"), "failed");

const snapshot = {
  isProcessing: true,
  processingPhotoIds: ["a", "b"],
  queuedPhotoIds: ["c"],
  selectedPhotoIds: ["a", "b", "c", "d"],
  photos: [{ id: "a" }, { id: "b" }, { id: "c" }, { id: "d", processedPath: "processed/d.jpg" }],
  progress: progress("Scenario · 1/2", 40),
  batchProgress: { current: 1, total: 4, estimatedEndAt: 10_000 },
};
assert.deepEqual(getProcessingPhotoView(snapshot, "a"), {
  stage: "processing",
  stageLabel: "Scenario · 1/2",
  percent: 40,
  etaSeconds: 5,
  worker: 0,
});
assert.deepEqual(getProcessingPhotoView(snapshot, "b"), {
  stage: "processing",
  worker: 1,
});
assert.deepEqual(getProcessingPhotoView(snapshot, "c"), { stage: "queued" });
assert.deepEqual(getProcessingPhotoView(snapshot, "d"), { stage: "completed" });
assert.deepEqual(
  getProcessingPhotoView({ ...snapshot, progress: progress("Scenario", 90, 2, false) }, "a"),
  { stage: "processing", stageLabel: "Scenario", worker: 0 }
);
assert.deepEqual(
  getProcessingPhotoView(
    {
      ...snapshot,
      processingPhotoIds: [],
      queuedPhotoIds: [],
      photos: [{ id: "d" }],
      progress: progress("Запуск Meitu…", 2, 0, false),
      batchProgress: { current: 0, total: 1 },
    },
    "d"
  ),
  { stage: "preparing" }
);

const now = 5_000;
assert.deepEqual(getProcessingBatchView(snapshot, now), {
  stage: "processing",
  stageLabel: "Scenario · 1/2",
  current: 1,
  total: 4,
  percent: 25,
  etaSeconds: 5,
});
assert.deepEqual(
  getProcessingBatchView(
    { ...snapshot, batchProgress: { current: 4, total: 4, estimatedEndAt: now } },
    now
  ),
  {
    stage: "completed",
    stageLabel: "Scenario · 1/2",
    current: 4,
    total: 4,
    percent: 100,
    etaSeconds: 0,
  }
);
assert.equal(
  getProcessingBatchView({ ...snapshot, batchProgress: { current: 1, total: 4 } }, now).etaSeconds,
  undefined
);
assert.equal(
  getProcessingBatchView({ ...snapshot, batchProgress: { current: 1, total: 0 } }, now).percent,
  undefined
);

let state = reduceProcessingProgress(
  { progress: null },
  {
    ...progress("Scenario · 1/2", 40),
    photoId: "a",
    attemptId: 1,
    batchId: "batch-1",
  }
);
assert.equal(state.progress.percent, 40);
const completedAttempt = state;
state = reduceProcessingProgress(state, {
  ...progress("Scenario · 1/2", 20),
  photoId: "a",
  attemptId: 1,
  batchId: "batch-1",
});
assert.equal(state, completedAttempt, "stale replay events must not reset progress");
state = reduceProcessingProgress(state, {
  ...progress("Scenario · 2/2", 55),
  photoId: "a",
  attemptId: 1,
  batchId: "batch-1",
});
assert.equal(state.progress.percent, 55, "forward stage transitions are accepted");
state = reduceProcessingProgress(state, {
  ...progress("Готово", 100, 0),
  photoId: "a",
  attemptId: 1,
  batchId: "batch-1",
});
const completed = state;
state = reduceProcessingProgress(state, {
  ...progress("Scenario · 1/2", 40),
  photoId: "a",
  attemptId: 1,
  batchId: "batch-1",
});
assert.equal(state, completed, "replayed actions after completion must be ignored");
state = reduceProcessingProgress(state, {
  ...progress("Восстановление сессии", 5, 8),
  photoId: "a",
  attemptId: 1,
  batchId: "batch-1",
});
assert.equal(state.progress.percent, 5, "explicit recovery may restart progress");
state = reduceProcessingProgress(state, {
  ...progress("Scenario · 1/2", 10),
  photoId: "a",
  attemptId: 2,
  batchId: "batch-1",
});
assert.equal(state.progress.percent, 10, "a new attempt may restart progress");
state = reduceProcessingProgress(state, {
  ...progress("Scenario · 1/2", 5),
  photoId: "b",
  attemptId: 1,
  batchId: "batch-1",
});
assert.equal(state.photoId, "b", "a new photo starts a new progress scope");
state = reduceProcessingProgress(state, {
  ...progress("Запуск Meitu…", 2, 0),
  photoId: "a",
  attemptId: 1,
  batchId: "batch-2",
});
assert.equal(state.batchId, "batch-2", "a new batch resets progress");
assert.equal(state.progress.percent, 2);

console.log("Processing progress checks passed");
