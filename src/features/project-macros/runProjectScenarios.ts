import { enabledSteps, loadMacros } from "@features/meitu/macroModel";
import {
  confirmMeituProjectExport,
  finishMeituProjectBatch,
  MAX_MEITU_WORKERS,
  type MeituProcessResult,
  openProjectPhotoInMeitu,
  prepareMeituProjectBatch,
  replayMeituMacro,
  saveMeituPhoto,
  saveProjectResult,
} from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";

import { useEditorStore } from "@/store/useEditorStore";

import {
  appliedChainSignature,
  canApplyProjectMacroChain,
  instantiateMacro,
} from "./projectMacroModel";

interface ProjectRunResult {
  total: number;
  saved: number;
  failures: string[];
  cancelled: boolean;
}

interface FirstPhoto {
  index: number;
  photo: PhotoItem;
  opened: MeituProcessResult;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export async function runProjectScenarios(
  sourcePhotoId: string,
  workerCount: number,
  signal: AbortSignal,
  reportActiveWorkers: (count: number) => void
): Promise<ProjectRunResult> {
  const {
    project,
    photos,
    recipes,
    selectedPhotoIds,
    isProcessing,
    isUpdatingPhotos,
    assignMacroChain,
    setProcessing,
    setProgress,
    setViewMode,
    syncProjectPhotos,
    addLog,
  } = useEditorStore.getState();

  if (!project || isProcessing || isUpdatingPhotos) {
    throw new Error("Сейчас нельзя запустить обработку проекта.");
  }
  const selectedPhotos = photos.filter((photo) => selectedPhotoIds.includes(photo.id));
  const savedScenarios = new Map(loadMacros().map((scenario) => [scenario.id, scenario]));
  const snapshot = (recipes[sourcePhotoId]?.macroChain ?? []).map((entry) => {
    const saved = savedScenarios.get(entry.sourceMacroId);
    return saved ? instantiateMacro(saved, entry.sourceMacroId, entry.id) : entry;
  });
  const signature = appliedChainSignature(snapshot);
  const targets = selectedPhotos.filter((photo) => canApplyProjectMacroChain(photo, signature));
  const scenarios = snapshot.map((scenario) => {
    const steps = enabledSteps(scenario);
    // Include input and ADB overhead in addition to the recorded delay.
    const plannedMs = steps.reduce((sum, step) => {
      const inputMs = step.type === "swipe" ? Math.min(step.durationMs ?? 300, 500) : 100;
      return sum + step.delayMs + inputMs + 250;
    }, 0);
    return { ...scenario, steps, plannedMs };
  });
  if (!selectedPhotos.length || !scenarios.length) {
    throw new Error("Выберите фотографии и сценарии.");
  }
  if (!targets.length) {
    throw new Error("Эти сценарии уже применены к выбранным фото.");
  }
  for (const scenario of scenarios) {
    if (!scenario.steps.length || scenario.steps.length > 200) {
      throw new Error(`«${scenario.name}»: нужно от 1 до 200 включённых действий.`);
    }
    if (!scenario.width || !scenario.height) {
      throw new Error(`«${scenario.name}»: запишите сценарий в редакторе.`);
    }
  }
  if (!assignMacroChain(sourcePhotoId, snapshot)) {
    throw new Error("Не удалось сохранить сценарии для выбранных фото.");
  }

  const total = targets.length;
  const plannedMs = scenarios.reduce((sum, scenario) => sum + scenario.plannedMs, 0);
  // Opening Meitu and exporting each result also take time outside the macro.
  const requestedWorkers = Number.isFinite(workerCount) ? Math.floor(workerCount) : 1;
  const workerLimit = Math.min(Math.max(1, requestedWorkers), MAX_MEITU_WORKERS, total);
  const estimatedEndAt = Date.now() + Math.ceil(total / workerLimit) * (plannedMs + 23_000);
  const targetIds = targets.map((photo) => photo.id);
  const pendingIds = new Set(targetIds);
  const activePhotos = new Map<number, string>();
  const failures: string[] = [];
  let saved = 0;
  let next = 0;
  let activeWorkers = 0;
  let runtimeFailed = false;
  let commit = Promise.resolve();
  const startedWorkers: number[] = [];
  const firstPhotos = new Map<number, FirstPhoto>();
  const failedWorkers = new Set<number>();
  const workerContexts = new Map<number, string>();
  setViewMode("after");
  const startedAt = performance.now();

  const recordFailure = (message: string) => {
    if (message.includes("Meitu Android runtime lost:")) runtimeFailed = true;
    failures.push(message);
    addLog(message);
  };
  const updateProcessingPhotos = () => {
    const activeIds = [...activePhotos.values()];
    const processingPhotoId = activeIds[0] ?? null;
    const state = useEditorStore.getState();
    setProcessing(
      true,
      state.progress,
      processingPhotoId,
      { current: saved, total, estimatedEndAt },
      [...pendingIds].filter((id) => !activeIds.includes(id)),
      activeIds
    );
  };
  const assignWorkerPhoto = (worker: number, photo: PhotoItem) => {
    activePhotos.set(worker, photo.id);
    updateProcessingPhotos();
  };
  let openChain: Promise<void> = Promise.resolve();
  const openSerialized = (path: string, worker: number): Promise<MeituProcessResult> => {
    const result = openChain.then(() => {
      if (runtimeFailed) throw new Error("Пакет остановлен после сбоя Android.");
      return openProjectPhotoInMeitu(path, worker);
    });
    openChain = result.then(
      () => undefined,
      () => undefined
    );
    return result;
  };

  const processPhoto = async (
    worker: number,
    _index: number,
    photo: PhotoItem,
    preopened?: MeituProcessResult
  ): Promise<boolean> => {
    let stage = "open";
    reportActiveWorkers(++activeWorkers);
    assignWorkerPhoto(worker, photo);
    try {
      const opened = preopened ?? (await openSerialized(photo.path, worker));
      opened.logs.forEach(addLog);

      let completedMs = 0;
      for (const scenario of scenarios) {
        const startPercent = 48 + Math.floor((44 * completedMs) / plannedMs);
        completedMs += scenario.plannedMs;
        const endPercent = 48 + Math.floor((44 * completedMs) / plannedMs);
        setProgress({
          stage: scenario.name,
          percent: startPercent,
          etaSeconds: Math.ceil((plannedMs - completedMs + scenario.plannedMs) / 1000),
          determinate: true,
        });
        await replayMeituMacro(scenario.steps, scenario.width, scenario.height, {
          projectWorker: worker,
          projectProgress: {
            stage: scenario.name,
            startPercent,
            endPercent,
            remainingMs: plannedMs - completedMs,
          },
        });
      }

      setProgress({
        stage: "Сохранение результата…",
        percent: 94,
        etaSeconds: 0,
        determinate: true,
      });
      stage = "export";
      const exported = await saveMeituPhoto(true, worker);
      exported.logs.forEach(addLog);
      if (!exported.processedPath) throw new Error("Meitu не вернула сохранённое фото.");
      const exportedPath = exported.processedPath;
      stage = "project save";
      const savedResult = commit.then(async () => {
        const updatedProject = await saveProjectResult(
          project.id,
          photo.id,
          exportedPath,
          signature
        );
        syncProjectPhotos(updatedProject, false, [photo.id]);
        saved++;
        pendingIds.delete(photo.id);
        activePhotos.delete(worker);
        updateProcessingPhotos();
      });
      commit = savedResult.catch(() => {});
      await savedResult;
      stage = "export confirmation";
      await confirmMeituProjectExport(worker);
      return true;
    } catch (error) {
      activePhotos.delete(worker);
      pendingIds.delete(photo.id);
      updateProcessingPhotos();
      const context =
        workerContexts.get(worker) ?? `worker_id=${worker} user_id=unknown display_id=unknown`;
      const message = `[export] ${context} stage=${stage} photo=${photo.name} error=${errorMessage(error)}`;
      console.error(message, error);
      recordFailure(message);
      return false;
    } finally {
      reportActiveWorkers(--activeWorkers);
    }
  };

  const processQueue = async (worker: number) => {
    if (failedWorkers.has(worker) || signal.aborted || runtimeFailed) return;
    const first = firstPhotos.get(worker);
    if (first) {
      firstPhotos.delete(worker);
      const completed = await processPhoto(worker, first.index, first.photo, first.opened);
      if (!completed) return;
    }
    while (!signal.aborted && next < total) {
      if (runtimeFailed) break;
      const index = next++;
      const photo = targets[index];
      const completed = await processPhoto(worker, index, photo);
      if (!completed) break;
    }
  };

  try {
    const workerIds = Array.from({ length: workerLimit }, (_, worker) => worker);
    for (const worker of workerIds) {
      activePhotos.set(worker, targets[worker].id);
    }
    setProcessing(
      true,
      { stage: "Запуск Meitu…", percent: 2, etaSeconds: 0 },
      targetIds[0],
      { current: 0, total, estimatedEndAt },
      targetIds.slice(workerLimit),
      [...activePhotos.values()]
    );
    startedWorkers.push(...workerIds);
    let preparedWorkers: number[] = [];
    if (!signal.aborted) {
      try {
        const preparation = await prepareMeituProjectBatch(workerIds);
        preparation.forEach(addLog);
        for (const message of preparation) {
          const match = /worker_id=(\d+) user_id=(\d+) display_id=(\d+)/.exec(message);
          if (match)
            workerContexts.set(
              Number(match[1]),
              `worker_id=${match[1]} user_id=${match[2]} display_id=${match[3]}`
            );
        }
        preparedWorkers = workerIds;
      } catch (error) {
        recordFailure(`Не запустился обработчик: ${errorMessage(error)}`);
      }
    }

    // The first photo of each worker is opened sequentially. openProjectPhotoInMeitu
    // returns only after the editor.ready barrier, so no macro starts before all workers are ready.
    for (const worker of preparedWorkers) {
      if (signal.aborted || runtimeFailed || next >= total) break;
      const index = next++;
      const photo = targets[index];
      reportActiveWorkers(++activeWorkers);
      assignWorkerPhoto(worker, photo);
      try {
        const opened = await openProjectPhotoInMeitu(photo.path, worker);
        firstPhotos.set(worker, { index, photo, opened });
      } catch (error) {
        failedWorkers.add(worker);
        activePhotos.delete(worker);
        pendingIds.delete(photo.id);
        updateProcessingPhotos();
        recordFailure(`${photo.name}: ${errorMessage(error)}`);
      } finally {
        reportActiveWorkers(--activeWorkers);
      }
    }

    const workerResults = await Promise.allSettled(
      preparedWorkers
        .filter((worker) => !failedWorkers.has(worker))
        .map((worker) => processQueue(worker))
    );
    for (const result of workerResults) {
      if (result.status === "rejected") {
        recordFailure(`Ошибка обработчика: ${errorMessage(result.reason)}`);
      }
    }
  } finally {
    for (const worker of startedWorkers.reverse()) {
      try {
        addLog(`Обработчик ${worker + 1} завершён: ${await finishMeituProjectBatch(worker)}`);
      } catch (error) {
        recordFailure(`Не удалось завершить сессию Meitu: ${errorMessage(error)}`);
      }
    }
    addLog(`Время обработки: ${Math.round((performance.now() - startedAt) / 1000)} сек`);
    setProcessing(false);
  }
  return { total, saved, failures, cancelled: signal?.aborted === true && saved < total };
}
