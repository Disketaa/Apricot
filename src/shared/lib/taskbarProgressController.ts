import { getCurrentWindow, type ProgressBarState,ProgressBarStatus } from "@tauri-apps/api/window";

import { type ActivityRegistry,createActivityRegistry } from "./activityRegistry.ts";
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
  let lastState: TaskbarProgressState = { status: "none" };
  let inFlight = false;
  let queued: TaskbarProgressState | null = null;
  let stopped = false;

  const apply = (state: TaskbarProgressState): void => {
    if (stopped) return;
    if (
      state.status === lastState.status &&
      (state.status !== "normal" || state.percent === (lastState as { percent: number }).percent)
    ) {
      return;
    }
    if (inFlight) {
      queued = state;
      return;
    }
    inFlight = true;
    lastState = state;
    const bar = toProgressBarState(state);
    void setProgressBar(bar)
      .catch(() => undefined)
      .finally(() => {
        inFlight = false;
        if (queued) {
          const next = queued;
          queued = null;
          apply(next);
        }
      });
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
      queued = null;
      lastState = { status: "none" };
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
