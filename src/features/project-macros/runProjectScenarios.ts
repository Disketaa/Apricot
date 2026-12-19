import { enabledSteps, loadMacros } from "@features/meitu/macroModel";
import {
  confirmMeituProjectExport,
  finishMeituProjectBatch,
  openProjectPhotoInMeitu,
  replayMeituMacro,
  saveMeituPhoto,
  saveProjectResult,
  startMeituProjectBatch,
} from "@shared/lib/tauri";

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
    setActivePhotoId,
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
  const workerLimit = Math.min(workerCount === 2 ? 2 : 1, total);
  const estimatedEndAt = Date.now() + Math.ceil(total / workerLimit) * (plannedMs + 23_000);
  const targetIds = targets.map((photo) => photo.id);
  const pendingIds = new Set(targetIds);
  const failures: string[] = [];
  let saved = 0;
  let next = 0;
  let activeWorkers = 0;
  let commit = Promise.resolve();
  const startedWorkers: number[] = [];
  setViewMode("after");
  const startedAt = performance.now();
  try {
    setProcessing(
      true,
      { stage: "Запуск Meitu…", percent: 2, etaSeconds: 0 },
      targetIds[0],
      { current: 1, total, estimatedEndAt },
      targetIds.slice(1)
    );
    const prepareWorker = async (worker: number) => {
      if (signal.aborted) return false;
      startedWorkers.push(worker);
      try {
        addLog(`Обработчик ${worker + 1}: ${await startMeituProjectBatch(worker)}`);
        return true;
      } catch (error) {
        const failure = `Не запустился обработчик ${worker + 1}: ${errorMessage(error)}`;
        failures.push(failure);
        addLog(failure);
        return false;
      }
    };
    const processQueue = async (worker: number) => {
      while (!signal.aborted && next < total) {
        const index = next++;
        const photo = targets[index];
        reportActiveWorkers(++activeWorkers);
        setProcessing(
          true,
          { stage: "Открытие фото в Meitu…", percent: 2, etaSeconds: 0 },
          photo.id,
          { current: index + 1, total, estimatedEndAt },
          [...pendingIds]
        );
        setActivePhotoId(photo.id);
        try {
          const opened = await openProjectPhotoInMeitu(photo.path, worker);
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
          const exported = await saveMeituPhoto(true, worker);
          exported.logs.forEach(addLog);
          if (!exported.processedPath) throw new Error("Meitu не вернула сохранённое фото.");
          const exportedPath = exported.processedPath;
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
          });
          commit = savedResult.catch(() => {});
          await savedResult;
          await confirmMeituProjectExport(worker);
          setProcessing(
            true,
            { stage: "Результат сохранён", percent: 100, etaSeconds: 0 },
            null,
            { current: saved, total, estimatedEndAt },
            [...pendingIds]
          );
        } catch (error) {
          const failure = `${photo.name}: ${errorMessage(error)}`;
          failures.push(failure);
          addLog(failure);
          break;
        } finally {
          reportActiveWorkers(--activeWorkers);
        }
      }
    };
    const primaryReady = await prepareWorker(0);
    await Promise.all([
      primaryReady && processQueue(0),
      workerLimit === 2 &&
        (async () => {
          if (await prepareWorker(1)) await processQueue(1);
        })(),
    ]);
  } finally {
    for (const worker of startedWorkers.reverse()) {
      try {
        addLog(`Обработчик ${worker + 1} завершён: ${await finishMeituProjectBatch(worker)}`);
      } catch (error) {
        const failure = `Не удалось завершить сессию Meitu: ${errorMessage(error)}`;
        failures.push(failure);
        addLog(failure);
      }
    }
    addLog(`Время обработки: ${Math.round((performance.now() - startedAt) / 1000)} сек`);
    setProcessing(false);
  }
  return { total, saved, failures, cancelled: signal?.aborted === true && saved < total };
}
