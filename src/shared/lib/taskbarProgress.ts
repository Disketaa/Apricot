export type TaskbarProgressState =
  { status: "none" } | { status: "indeterminate" } | { status: "normal"; percent: number };

export type TaskbarProgressInput = { progress: number | null };

export function aggregateTaskbarProgress(
  activities: readonly TaskbarProgressInput[]
): TaskbarProgressState {
  if (activities.length === 0) return { status: "none" };

  let indeterminateCount = 0;
  let determinateSum = 0;
  let determinateCount = 0;
  for (const activity of activities) {
    if (activity.progress === null || !Number.isFinite(activity.progress)) {
      indeterminateCount += 1;
    } else {
      determinateSum += Math.min(1, Math.max(0, activity.progress));
      determinateCount += 1;
    }
  }

  if (indeterminateCount > 0) return { status: "indeterminate" };
  return {
    status: "normal",
    percent: Math.round((determinateSum / determinateCount) * 100),
  };
}

export interface EditorActivitySource {
  isProcessing: boolean;
  batchProgress: { current: number; total: number } | null;
  progress: { determinate?: boolean; percent?: number } | null;
  isUpdatingPhotos: boolean;
  pendingImportCount: number;
}

export interface ActivityUpdate {
  id: string;
  present: boolean;
  progress: number | null;
}

export function editorTaskbarActivities(state: EditorActivitySource): ActivityUpdate[] {
  const updates: ActivityUpdate[] = [];
  let progress: number | null = null;
  if (state.batchProgress && state.batchProgress.total > 0) {
    progress = Math.min(1, state.batchProgress.current / state.batchProgress.total);
  } else if (state.progress?.determinate && typeof state.progress.percent === "number") {
    progress = Math.min(1, Math.max(0, state.progress.percent / 100));
  }
  updates.push({ id: "meitu-processing", present: state.isProcessing, progress });
  updates.push({ id: "photo-update", present: state.isUpdatingPhotos, progress: null });
  updates.push({
    id: "photo-import",
    present: state.pendingImportCount > 0,
    progress: null,
  });
  return updates;
}
