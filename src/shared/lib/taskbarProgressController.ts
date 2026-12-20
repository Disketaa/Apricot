import { getCurrentWindow, type ProgressBarState, ProgressBarStatus } from "@tauri-apps/api/window";

import { type ActivityRegistry, createActivityRegistry } from "./activityRegistry.ts";
import {
  aggregateTaskbarProgress,
  type EditorActivitySource,
  editorTaskbarActivities,
  type TaskbarProgressState,
} from "./taskbarProgress.ts";

const singletonRegistry = createActivityRegistry();

export const taskbarActivities: ActivityRegistry = singletonRegistry;

function toProgressBarState(state: TaskbarProgressState): ProgressBarState | null {
  switch (state.status) {
    case "none":
      return null;
    case "indeterminate":
      return { status: ProgressBarStatus.Indeterminate };
    case "normal":
      return { status: ProgressBarStatus.Normal, progress: state.percent };
  }
}

export interface TaskbarProgressController {
  stop: () => Promise<void>;
}

export function startTaskbarProgressController(
  registry: ActivityRegistry = singletonRegistry,
  setProgressBar: (state: ProgressBarState | null) => Promise<void> = (state) =>
    state === null
      ? getCurrentWindow().setProgressBar({ status: ProgressBarStatus.None })
      : getCurrentWindow().setProgressBar(state)
): TaskbarProgressController {
  let applied: TaskbarProgressState = { status: "none" };
  let inFlight: TaskbarProgressState | null = null;
  let inFlightSettled: Promise<void> = Promise.resolve();
  let desired: TaskbarProgressState | null = null;
  let stopped = false;

  const sameState = (a: TaskbarProgressState, b: TaskbarProgressState): boolean =>
    a.status === b.status &&
    (a.status !== "normal" || a.percent === (b as { percent: number }).percent);

  const dispatch = (state: TaskbarProgressState): void => {
    if (stopped) return;
    inFlight = state;
    inFlightSettled = setProgressBar(toProgressBarState(state))
      .then(() => {
        applied = state;
      })
      .catch(() => undefined)
      .finally(() => {
        inFlight = null;
        if (stopped) return;
        if (desired) {
          const next = desired;
          desired = null;
          if (sameState(next, applied)) return;
          dispatch(next);
        }
      });
  };

  const apply = (state: TaskbarProgressState): void => {
    if (stopped) return;
    if (inFlight) {
      desired = state;
      return;
    }
    if (sameState(state, applied)) return;
    dispatch(state);
  };

  const recompute = () => {
    apply(aggregateTaskbarProgress(registry.snapshot()));
  };

  const unsubscribe = registry.subscribe(recompute);
  recompute();

  return {
    stop: async () => {
      stopped = true;
      unsubscribe();
      desired = null;
      await inFlightSettled;
      await setProgressBar(null).catch(() => undefined);
    },
  };
}

export function applyActivityUpdates(
  registry: ActivityRegistry,
  updates: readonly { id: string; present: boolean; progress: number | null }[]
): void {
  for (const update of updates) {
    if (update.present) {
      registry.register(update.id, update.progress);
    } else {
      registry.unregister(update.id);
    }
  }
}

export function startEditorTaskbarBridge(
  registry: ActivityRegistry = singletonRegistry,
  store: {
    getState: () => EditorActivitySource;
    subscribe: (fn: (state: EditorActivitySource) => void) => () => void;
  }
): () => void {
  applyActivityUpdates(registry, editorTaskbarActivities(store.getState()));
  return store.subscribe((state) => {
    applyActivityUpdates(registry, editorTaskbarActivities(state));
  });
}

let started: TaskbarProgressController | null = null;

export async function initTaskbarProgress(): Promise<TaskbarProgressController> {
  if (started) return started;
  const { useEditorStore } = await import("@/store/useEditorStore");
  const stopBridge = startEditorTaskbarBridge(undefined, useEditorStore);
  const controller = startTaskbarProgressController();
  started = {
    stop: async () => {
      stopBridge();
      await controller.stop();
      started = null;
    },
  };
  return started;
}
