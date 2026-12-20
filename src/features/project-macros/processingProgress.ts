import type { MeituProgress } from "../../shared/lib/tauri";

export type ProcessingStage =
  "queued" | "preparing" | "processing" | "recovering" | "exporting" | "completed" | "failed";

export interface ProcessingPhotoRecord {
  id: string;
  processedPath?: string;
}

export interface ProcessingBatchRecord {
  current: number;
  total: number;
  estimatedEndAt?: number;
}

export interface ProcessingRuntimeSnapshot {
  isProcessing: boolean;
  processingPhotoIds: string[];
  queuedPhotoIds: string[] | null;
  selectedPhotoIds: string[];
  photos: ProcessingPhotoRecord[];
  progress: MeituProgress | null;
  batchProgress: ProcessingBatchRecord | null;
}

export interface ProcessingPhotoView {
  stage: ProcessingStage;
  worker?: number;
  stageLabel?: string;
  percent?: number;
  etaSeconds?: number;
}

export interface ProcessingBatchView {
  stage: ProcessingStage;
  stageLabel?: string;
  current?: number;
  total?: number;
  percent?: number;
  etaSeconds?: number;
}

export interface ProcessingProgressEvent extends MeituProgress {
  photoId?: string;
  attemptId?: string | number;
  batchId?: string | number;
  reset?: boolean;
}

export interface ProcessingProgressState {
  progress: MeituProgress | null;
  photoId?: string;
  attemptId?: string | number;
  batchId?: string | number;
}

function validPercent(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= 100
    ? value
    : undefined;
}

function validEta(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : undefined;
}

function validCount(value: unknown): number | undefined {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 ? value : undefined;
}

export function classifyProcessingStage(stage: string | null | undefined): ProcessingStage {
  const normalized = stage?.trim().toLowerCase() ?? "";
  if (!normalized) return "processing";
  if (
    normalized.includes("ошиб") ||
    normalized.includes("failed") ||
    normalized.includes("error")
  ) {
    return "failed";
  }
  if (normalized.includes("восстанов") || normalized.includes("recover")) return "recovering";
  if (
    normalized.includes("запуск") ||
    normalized.includes("подготов") ||
    normalized.includes("prepar")
  ) {
    return "preparing";
  }
  if (normalized.includes("сохран") || normalized.includes("export")) return "exporting";
  if (
    normalized.includes("готов") ||
    normalized.includes("complete") ||
    normalized.includes("saved")
  ) {
    return "completed";
  }
  return "processing";
}

function photoProgress(
  progress: MeituProgress | null
): Pick<ProcessingPhotoView, "stageLabel" | "percent" | "etaSeconds"> & { stage: ProcessingStage } {
  if (!progress) return { stage: "processing" };
  const determinate = progress.determinate === true;
  const percent = determinate ? validPercent(progress.percent) : undefined;
  const etaSeconds = determinate ? validEta(progress.etaSeconds) : undefined;
  return {
    stage: classifyProcessingStage(progress.stage),
    stageLabel: progress.stage,
    ...(percent === undefined ? {} : { percent }),
    ...(etaSeconds === undefined ? {} : { etaSeconds }),
  };
}

export function getProcessingPhotoView(
  snapshot: ProcessingRuntimeSnapshot,
  photoId: string
): ProcessingPhotoView | null {
  if (!snapshot.isProcessing) return null;
  const activeIndex = snapshot.processingPhotoIds.indexOf(photoId);
  if (activeIndex >= 0) {
    const reported =
      activeIndex === 0 ? photoProgress(snapshot.progress) : { stage: "processing" as const };
    return { ...reported, worker: activeIndex };
  }
  if (snapshot.queuedPhotoIds?.includes(photoId)) return { stage: "queued" };
  const photo = snapshot.photos.find((item) => item.id === photoId);
  if (photo?.processedPath) return { stage: "completed" };
  if (
    snapshot.selectedPhotoIds.includes(photoId) &&
    snapshot.batchProgress?.current === 0 &&
    classifyProcessingStage(snapshot.progress?.stage) === "preparing"
  ) {
    return { stage: "preparing" };
  }
  return null;
}

export function getProcessingBatchView(
  snapshot: ProcessingRuntimeSnapshot,
  now = Date.now()
): ProcessingBatchView | null {
  if (!snapshot.isProcessing) return null;
  const batch = snapshot.batchProgress;
  const current = validCount(batch?.current);
  const total = validCount(batch?.total);
  const percent =
    current !== undefined && total !== undefined && total > 0 && current <= total
      ? (current / total) * 100
      : undefined;
  const estimatedEndAt = validEta(batch?.estimatedEndAt);
  return {
    stage:
      current !== undefined && total !== undefined && total > 0 && current === total
        ? "completed"
        : classifyProcessingStage(snapshot.progress?.stage),
    stageLabel: snapshot.progress?.stage,
    current,
    total,
    percent,
    etaSeconds:
      estimatedEndAt === undefined
        ? undefined
        : Math.max(0, Math.ceil((estimatedEndAt - now) / 1000)),
  };
}

function acceptProgress(
  state: ProcessingProgressState,
  event: ProcessingProgressEvent
): ProcessingProgressState {
  return {
    progress: event,
    photoId: event.photoId ?? state.photoId,
    attemptId: event.attemptId ?? state.attemptId,
    batchId: event.batchId ?? state.batchId,
  };
}

export function reduceProcessingProgress(
  state: ProcessingProgressState,
  event: ProcessingProgressEvent
): ProcessingProgressState {
  const newBatch =
    event.batchId !== undefined && state.batchId !== undefined && event.batchId !== state.batchId;
  const newPhoto =
    event.photoId !== undefined && state.photoId !== undefined && event.photoId !== state.photoId;
  const newAttempt =
    event.attemptId !== undefined &&
    state.attemptId !== undefined &&
    event.attemptId !== state.attemptId;
  const explicitRecovery = classifyProcessingStage(event.stage) === "recovering";
  if (
    state.progress === null ||
    event.reset === true ||
    newBatch ||
    newPhoto ||
    newAttempt ||
    explicitRecovery
  ) {
    return acceptProgress(state, event);
  }

  const current = state.progress;
  const currentPercent = validPercent(current.percent);
  const nextPercent = validPercent(event.percent);
  const bothDeterminate = current.determinate !== false && event.determinate !== false;
  if (
    bothDeterminate &&
    currentPercent !== undefined &&
    nextPercent !== undefined &&
    nextPercent < currentPercent
  ) {
    return state;
  }
  if (
    event.stage === current.stage &&
    event.percent === current.percent &&
    event.etaSeconds === current.etaSeconds &&
    event.determinate === current.determinate
  ) {
    return state;
  }
  return acceptProgress(state, event);
}
