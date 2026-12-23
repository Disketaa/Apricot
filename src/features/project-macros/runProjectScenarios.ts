import { enabledSteps, loadMacros } from "@features/meitu/macroModel";
import type { MeituTemplateBinding } from "@features/meitu-templates/templateBindings";
import {
  applyProjectMeituTemplate,
  cancelMeituReplay,
  cleanupMeituProjectStorage,
  confirmMeituProjectExport,
  finishAndroidAnimationBatch,
  finishMeituProjectBatch,
  MAX_MEITU_WORKERS,
  notifyProcessingTerminal,
  prepareMeituProjectBatch,
  type ProcessingNotificationReason,
  type ProjectTemplatePhotoRequest,
  recoverMeituProjectRuntime,
  replayMeituMacro,
  reserveAndroidAnimationBatch,
  saveMeituPhoto,
  saveProjectDiagnostic,
  saveProjectResult,
} from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";

import { useEditorStore } from "@/store/useEditorStore";

import { classifyExportJobFailure } from "./exportOutcome";
import {
  openProjectPhotoWithRecovery,
  recoverProjectPhotoSession,
} from "./openProjectPhotoWithRecovery";
import {
  nextPrefetchJob,
  prefetchJobs,
  prefetchLog,
  uniquePrefetchResultStep,
} from "./prefetchPipeline";
import { startDiagnostics } from "./projectDiagnostics";
import {
  findPersistedProjectExportPath,
  isProjectRuntimeLoss,
  isRetryableRuntimeRecovery,
  MAX_RUNTIME_RECOVERY_ATTEMPTS,
  shouldStopProjectRuntime,
} from "./projectExportRecovery";
import {
  appliedChainSignature,
  canApplyProjectMacroChain,
  instantiateMacro,
} from "./projectMacroModel";
import {
  appliedTemplateChainSignature,
  canApplyProjectTemplateChain,
  resolveProjectTemplateChain,
} from "./projectTemplateModel";
import {
  createWorkerQueue,
  preparedProjectWorkers,
  runQueuedWorker,
  runWithWorkerRecovery,
} from "./workerQueue";

interface ProjectRunResult {
  total: number;
  saved: number;
  failures: string[];
  cancelled: boolean;
  restoreFailed?: boolean;
}

interface PhotoAttemptContext {
  stage: string;
  hostStored: boolean;
  persistedPath?: string;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function runProjectScenarios(
  sourcePhotoId: string,
  workerCount: number,
  signal: AbortSignal,
  reportActiveWorkers: (count: number) => void
): Promise<ProjectRunResult> {
  return runProjectChain(sourcePhotoId, workerCount, signal, reportActiveWorkers, "scenario");
}

export function runProjectTemplates(
  sourcePhotoId: string,
  signal: AbortSignal,
  selectedTemplates?: MeituTemplateBinding[]
): Promise<ProjectRunResult> {
  return runProjectChain(sourcePhotoId, 1, signal, () => undefined, "template", selectedTemplates);
}

async function runProjectChain(
  sourcePhotoId: string,
  workerCount: number,
  signal: AbortSignal,
  reportActiveWorkers: (count: number) => void,
  kind: "scenario" | "template",
  selectedTemplates?: MeituTemplateBinding[]
): Promise<ProjectRunResult> {
  const {
    project,
    photos,
    recipes,
    selectedPhotoIds,
    isProcessing,
    isUpdatingPhotos,
    assignMacroChain,
    assignTemplateChain,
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
  const recipe = recipes[sourcePhotoId];
  const templateChain = selectedTemplates ?? recipe?.templateChain ?? [];
  const templates =
    kind === "template"
      ? templateChain.length
        ? resolveProjectTemplateChain(templateChain)
        : []
      : undefined;
  const savedScenarios = new Map(
    kind === "scenario" ? loadMacros().map((scenario) => [scenario.id, scenario]) : []
  );
  const snapshot = (kind === "scenario" ? (recipe?.macroChain ?? []) : []).map((entry) => {
    const saved = savedScenarios.get(entry.sourceMacroId);
    return saved ? instantiateMacro(saved, entry.sourceMacroId, entry.id) : entry;
  });
  const signature = templates
    ? appliedTemplateChainSignature(templates)
    : appliedChainSignature(snapshot);
  const targets = selectedPhotos.filter((photo) =>
    templates
      ? canApplyProjectTemplateChain(photo, signature)
      : canApplyProjectMacroChain(photo, signature)
  );
  const scenarios = snapshot.map((scenario) => {
    const steps = enabledSteps(scenario);
    // Include input and ADB overhead in addition to the recorded delay.
    const plannedMs = steps.reduce((sum, step) => {
      const inputMs = step.type === "swipe" ? Math.min(step.durationMs ?? 300, 500) : 100;
      return (
        sum + step.delayMs + (step.wait?.mode === "fixed" ? step.wait.fixedMs : 0) + inputMs + 250
      );
    }, 0);
    return { ...scenario, steps, plannedMs };
  });
  if (!selectedPhotos.length || !(templates?.length ?? scenarios.length)) {
    throw new Error(
      templates ? "Выберите фотографии и шаблоны." : "Выберите фотографии и сценарии."
    );
  }
  if (!targets.length) {
    throw new Error(
      templates
        ? "Все шаблоны уже применены к выбранным фото."
        : "Эти сценарии уже применены к выбранным фото."
    );
  }
  for (const scenario of scenarios) {
    if (!scenario.steps.length || scenario.steps.length > 200) {
      throw new Error(`«${scenario.name}»: нужно от 1 до 200 включённых действий.`);
    }
    if (!scenario.width || !scenario.height) {
      throw new Error(`«${scenario.name}»: запишите сценарий в редакторе.`);
    }
  }
  const assigned = templates
    ? assignTemplateChain(sourcePhotoId, templates)
    : assignMacroChain(sourcePhotoId, snapshot);
  if (!assigned) {
    throw new Error(
      templates
        ? "Не удалось сохранить шаблоны для выбранных фото."
        : "Не удалось сохранить сценарии для выбранных фото."
    );
  }

  const total = targets.length;
  const plannedMs = scenarios.reduce((sum, scenario) => sum + scenario.plannedMs, 0);
  // Opening Meitu and exporting each result also take time outside the macro.
  const requestedWorkers = Number.isFinite(workerCount) ? Math.floor(workerCount) : 1;
  const workerLimit = Math.min(Math.max(1, requestedWorkers), MAX_MEITU_WORKERS, 3, total);
  const estimatedEndAt = templates
    ? undefined
    : Date.now() + Math.ceil(total / workerLimit) * (plannedMs + 23_000);
  const targetIds = targets.map((photo) => photo.id);
  const pendingIds = new Set(targetIds);
  const activePhotos = new Map<number, string>();
  const failures: string[] = [];
  let saved = 0;
  let activeWorkers = 0;
  let runtimeFailed = false;
  let runtimeResumeBlocked = false;
  let requireNoExportProof = false;
  let pendingConfirmation: { worker: number; path: string } | undefined;
  let runtimeRecoveryAttempts = 0;
  let commit = Promise.resolve();
  const startedWorkers: number[] = [];
  const animationRunId = `project-${crypto.randomUUID()}`;
  const prefetchTap =
    !templates && workerLimit === 1 && total > 1 ? uniquePrefetchResultStep(scenarios) : undefined;
  const plannedPrefetchJobs = prefetchTap
    ? prefetchJobs(
        animationRunId,
        targets.map((photo) => ({ photoId: photo.id, path: photo.path }))
      )
    : [];
  let animationReserved = false;
  let restoreFailed = false;
  let confirmedExports = 0;
  let failedPhotos = 0;
  let queueCrashed = false;
  let workerCrashed = false;
  let sessionFinalizeFailed = false;
  // Hoisted for the global run boundary in the finally block.
  let preparedWorkers: number[] = [];
  const globalWorkerIds = Array.from({ length: workerLimit }, (_, worker) => worker);
  const finishedWorkers = new Set<number>();
  const workerContexts = new Map<number, string>();
  const workerOpenCounts = new Map<number, number>();
  setViewMode("after");
  const startedAt = performance.now();
  const diagnostics = startDiagnostics(
    animationRunId,
    templates ? "templates" : "scenarios",
    workerLimit,
    total,
    saveProjectDiagnostic
  );

  const recordFailure = (
    message: string,
    stage = "queue",
    failureKind: "stopped" | "finalization" = "stopped"
  ) => {
    if (message.includes("Meitu Android runtime lost:")) runtimeFailed = true;
    failures.push(message);
    if (!message.startsWith("[export]")) diagnostics.failure(stage, message, failureKind);
    addLog(message);
  };
  const rememberWorkerContexts = (messages: string[]) => {
    for (const message of messages) {
      const match = /worker_id=(\d+) user_id=(\d+) display_id=(\d+)/.exec(message);
      if (match)
        workerContexts.set(
          Number(match[1]),
          "worker_id=" + match[1] + " user_id=" + match[2] + " display_id=" + match[3]
        );
    }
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

  const processPhotoAttempt = async (
    worker: number,
    job: number,
    photo: PhotoItem,
    context: PhotoAttemptContext
  ): Promise<boolean> => {
    if (runtimeFailed) throw new Error("Пакет остановлен после сбоя Android.");
    context.stage = "open";
    diagnostics.stage(worker, job + 1, context.stage);
    const previousOpens = workerOpenCounts.get(worker) ?? 0;
    const openingStarted = performance.now();
    const projectTemplate: ProjectTemplatePhotoRequest | undefined = templates
      ? {
          runId: animationRunId,
          projectId: project.id,
          photoId: photo.id,
          templateNames: templates.map((template) => template.meituName),
        }
      : undefined;
    const opened = await openProjectPhotoWithRecovery(
      photo.path,
      worker,
      previousOpens > 0,
      signal,
      (reason, detail) =>
        addLog(`[worker] worker_id=${worker} recovery_reason=${reason} ${detail}`),
      { recover: false, prefetchJob: plannedPrefetchJobs[job], projectTemplate }
    );
    workerOpenCounts.set(worker, previousOpens + 1);
    addLog(
      `[worker] worker_id=${worker} photo=${photo.name} opening_attempt=${previousOpens === 0 ? "cold" : "warm"} opening_ms=${Math.round(performance.now() - openingStarted)} readiness_ms=${opened.readinessMs ?? "unavailable"} reuse_count=${previousOpens}`
    );
    opened.logs.forEach((line) => {
      addLog(line);
      if (line.startsWith("[project.template-retry]")) diagnostics.note(line);
    });
    if (opened.prefetch) addLog(prefetchLog(opened.prefetch));
    if (signal.aborted || runtimeFailed) return false;

    context.stage = templates ? "template application" : "replay";
    diagnostics.stage(worker, job + 1, context.stage);
    if (templates) {
      for (const [index, template] of templates.entries()) {
        if (signal.aborted || runtimeFailed) return false;
        setProgress({
          stage: template.meituName,
          percent: 48 + Math.floor((44 * index) / templates.length),
          etaSeconds: 0,
          determinate: true,
        });
        const proof = await applyProjectMeituTemplate(template.meituName, animationRunId, {
          projectId: project.id,
          photoId: photo.id,
        });
        if (signal.aborted) return false;
        if (!proof.application)
          throw new Error(`Meitu не подтвердил применение шаблона «${template.meituName}».`);
        if (opened.logs.some((line) => line.startsWith("[project.template-retry]"))) {
          diagnostics.note(
            `worker=${worker} job=${job + 1} template_retry_verified delta=${proof.application.meanDelta}`
          );
        }
        addLog(
          `[template] photo=${photo.name} index=${index + 1}/${templates.length} display_id=${proof.displayId} marker_ms=${proof.application.markerMs}`
        );
      }
    }

    let completedMs = 0;
    for (const [scenarioIndex, scenario] of scenarios.entries()) {
      if (signal.aborted || runtimeFailed) return false;
      const startPercent = 48 + Math.floor((44 * completedMs) / plannedMs);
      completedMs += scenario.plannedMs;
      const endPercent = 48 + Math.floor((44 * completedMs) / plannedMs);
      setProgress({
        stage: scenario.name,
        percent: startPercent,
        etaSeconds: Math.ceil((plannedMs - completedMs + scenario.plannedMs) / 1000),
        determinate: true,
      });
      const prefetchNext =
        prefetchTap?.scenario === scenarioIndex
          ? nextPrefetchJob(plannedPrefetchJobs, job, signal.aborted)
          : undefined;
      await replayMeituMacro(scenario.steps, scenario.width, scenario.height, {
        projectWorker: worker,
        prefetchResultStep: prefetchNext ? prefetchTap?.step : undefined,
        prefetchNext,
        projectProgress: {
          stage: scenario.name,
          startPercent,
          endPercent,
          remainingMs: plannedMs - completedMs,
        },
      });
    }

    if (signal.aborted || runtimeFailed) return false;

    setProgress({
      stage: "Сохранение результата…",
      percent: 94,
      etaSeconds: 0,
      determinate: true,
    });
    context.stage = "export";
    diagnostics.stage(worker, job + 1, context.stage);
    const exported = await saveMeituPhoto(true, worker);
    exported.logs.forEach(addLog);
    if (!exported.processedPath) throw new Error("Meitu не вернула сохранённое фото.");
    const exportedPath = exported.processedPath;
    if (diagnostics) diagnostics.workers[worker].exported++;
    context.stage = "project save";
    diagnostics.stage(worker, job + 1, context.stage);
    const savedResult = commit.then(async () => {
      const updatedProject = await saveProjectResult(project.id, photo.id, exportedPath, signature);
      context.hostStored = true;
      context.persistedPath = findPersistedProjectExportPath(updatedProject, photo.id);
      diagnostics.workers[worker].saved++;
      diagnostics.note(`worker=${worker} job=${job + 1} host_save=ok`);
      syncProjectPhotos(updatedProject, false, [photo.id]);
      saved++;
      pendingIds.delete(photo.id);
      activePhotos.delete(worker);
      updateProcessingPhotos();
    });
    commit = savedResult.catch(() => {});
    await savedResult;
    // Once the project save commits, confirmation failures must never trigger
    // a photo retry: the persisted photo and its export recovery duty remain.
    context.stage = "export confirmation";
    diagnostics.stage(worker, job + 1, context.stage);
    if (!context.persistedPath) throw new Error("Проект не вернул путь сохранённого фото.");
    await confirmMeituProjectExport(worker, true, context.persistedPath);
    confirmedExports++;
    diagnostics.workers[worker].confirmed++;
    diagnostics.note(`worker=${worker} job=${job + 1} export_confirmation=ok`);
    return true;
  };

  const processPhoto = async (worker: number, job: number, photo: PhotoItem): Promise<boolean> => {
    let context: PhotoAttemptContext = { stage: "open", hostStored: false };
    let attemptNumber = 0;
    let lastAttemptError: unknown;
    let templateRecoveryCause: string | undefined;
    reportActiveWorkers(++activeWorkers);
    assignWorkerPhoto(worker, photo);
    try {
      const result = await runWithWorkerRecovery(
        async () => {
          attemptNumber += 1;
          const attemptStarted = performance.now();
          context = { stage: "open", hostStored: false };
          try {
            const value = await processPhotoAttempt(worker, job, photo, context);
            addLog(
              `[worker] worker_id=${worker} photo=${photo.name} attempt=${attemptNumber} outcome=${value ? "success" : "stopped"} duration_ms=${Math.round(performance.now() - attemptStarted)}`
            );
            return value;
          } catch (error) {
            lastAttemptError = error;
            diagnostics.failure(
              "worker=" +
                worker +
                " job=" +
                (job + 1) +
                " attempt=" +
                attemptNumber +
                " stage=" +
                context.stage,
              errorMessage(error)
            );
            addLog(
              `[worker] worker_id=${worker} photo=${photo.name} attempt=${attemptNumber} outcome=failed stage=${context.stage} error=${errorMessage(error)} duration_ms=${Math.round(performance.now() - attemptStarted)}`
            );
            throw error;
          }
        },
        async (resetRecovery) => {
          const recoveryStarted = performance.now();
          const preparingNextPhoto = templateRecoveryCause !== undefined && resetRecovery;
          const diagnosticOperation = preparingNextPhoto
            ? "local_next_photo_reset"
            : "local_recovery";
          diagnostics.note(
            `worker=${worker} job=${job + 1} ${diagnosticOperation}=started reset=${resetRecovery}`
          );
          addLog(
            `[worker] worker_id=${worker} photo=${photo.name} recovery_reset=${resetRecovery} original_error=${errorMessage(lastAttemptError)}`
          );
          try {
            const detail = await recoverProjectPhotoSession(
              worker,
              resetRecovery,
              templateRecoveryCause ? animationRunId : undefined
            );
            if (templateRecoveryCause) {
              diagnostics.note(`template_retry cause=${templateRecoveryCause} ${detail}`);
              if (resetRecovery) {
                workerOpenCounts.delete(worker);
                rememberWorkerContexts([detail]);
              }
            }
            if (!preparingNextPhoto) diagnostics.workers[worker].recovery++;
            diagnostics.note(
              `worker=${worker} job=${job + 1} ${diagnosticOperation}=ok reset=${resetRecovery}`
            );
            addLog(
              `[worker] worker_id=${worker} photo=${photo.name} cold_restart_ms=${Math.round(performance.now() - recoveryStarted)} outcome=success detail=${detail}`
            );
            return detail;
          } catch (error) {
            if (!preparingNextPhoto) diagnostics.workers[worker].recoveryFailed++;
            diagnostics.failure(
              `worker=${worker} job=${job + 1} ${diagnosticOperation}`,
              errorMessage(error)
            );
            addLog(
              `[worker] worker_id=${worker} photo=${photo.name} cold_restart_ms=${Math.round(performance.now() - recoveryStarted)} outcome=failed error=${errorMessage(error)} retirement_reason=recovery_failed`
            );
            throw error;
          }
        },
        (error) => {
          const message = errorMessage(error);
          if (templateRecoveryCause) {
            // Recover only the worker for the next job, never this photo again.
            return (
              templateRecoveryCause === "effect-unconfirmed" &&
              attemptNumber === 2 &&
              job + 1 < total &&
              context.stage === "template application" &&
              !context.hostStored &&
              !signal.aborted &&
              !runtimeFailed &&
              !shouldStopProjectRuntime(message) &&
              message.startsWith("[project-template-retry:effect-unconfirmed] ")
            );
          }
          if (
            templates &&
            context.stage === "template application" &&
            attemptNumber === 1 &&
            !runtimeFailed &&
            !signal.aborted &&
            !context.hostStored &&
            !shouldStopProjectRuntime(message)
          ) {
            const retryKind = message.startsWith("[project-template-retry:empty-catalog] ")
              ? "empty-catalog"
              : message.startsWith("[project-template-retry:effect-unconfirmed] ")
                ? "effect-unconfirmed"
                : undefined;
            if (retryKind) {
              templateRecoveryCause = retryKind;
              diagnostics.note(
                `worker=${worker} job=${job + 1} template_retry_started cause=${retryKind}`
              );
              return true;
            }
          }
          return (
            !runtimeFailed &&
            !signal.aborted &&
            !shouldStopProjectRuntime(message) &&
            !message.includes("unconfirmed export remains") &&
            !context.hostStored &&
            (context.stage === "open" || context.stage === "replay")
          );
        },
        () => signal.aborted || runtimeFailed
      );
      const skippedAfterTemplateRetry =
        templateRecoveryCause === "effect-unconfirmed" &&
        result.status === "failed" &&
        !result.workerRetired;
      if (templateRecoveryCause) {
        diagnostics.note(
          `worker=${worker} job=${job + 1} template_retry_result=${result.status} confirmed_export=${result.status === "success" && result.value}`
        );
        if (result.status === "failed" && !skippedAfterTemplateRetry) runtimeResumeBlocked = true;
      }
      if (result.status === "cancelled") {
        pendingIds.delete(photo.id);
        return false;
      }
      if (result.status === "success") {
        return result.value && !runtimeFailed && !signal.aborted;
      }

      // Runtime loss is shared regardless of whether the photo was persisted
      // or whether cleanup is pending. Check both error channels before the
      // export outcome can classify the photo as a local cleanup failure.
      const lostRuntime =
        !templateRecoveryCause &&
        (isProjectRuntimeLoss(result.photoError) || isProjectRuntimeLoss(result.error));
      const beforeExport =
        !context.hostStored &&
        (context.stage === "open" ||
          context.stage === "replay" ||
          context.stage === "template application");
      if (
        lostRuntime &&
        workerLimit === 1 &&
        context.hostStored &&
        context.persistedPath &&
        context.stage === "export confirmation" &&
        !signal.aborted
      ) {
        runtimeFailed = true;
        pendingConfirmation = { worker, path: context.persistedPath };
        return false;
      }
      if (
        lostRuntime &&
        workerLimit === 1 &&
        !context.hostStored &&
        context.stage === "export" &&
        !signal.aborted
      ) {
        runtimeFailed = true;
        requireNoExportProof = true;
        return false;
      }
      if (!beforeExport) runtimeResumeBlocked = true;
      if (lostRuntime) {
        runtimeFailed = true;
        if (workerLimit === 1 && beforeExport && !signal.aborted) {
          // Leave this photo pending. A fresh scoped display restarts it from
          // its original, not from the interrupted editor or a mid-macro step.
          return false;
        }
      }
      const workerContext =
        workerContexts.get(worker) ?? `worker_id=${worker} user_id=unknown display_id=unknown`;
      const outcome = classifyExportJobFailure(context.stage, context.hostStored, signal.aborted);
      if (outcome.countedFailed) failedPhotos++;
      if (outcome.pendingCleanup) {
        if (lostRuntime)
          recordFailure(
            "Android отключился до подтверждения. Сохранённое фото не будет обработано повторно."
          );
        diagnostics.note(`worker=${worker} job=${job + 1} saved=true cleanup_pending=true`);
        addLog(
          `[export] ${workerContext} stage=${context.stage} photo=${photo.name} saved=true cleanup_pending=${errorMessage(result.photoError)}`
        );
      } else {
        if (diagnostics) diagnostics.workers[worker].failed++;
        const message = `[export] ${workerContext} stage=${context.stage} photo=${photo.name} error=${errorMessage(result.photoError)}`;
        console.error(message, result.photoError);
        diagnostics.failure(
          `worker=${worker} job=${job + 1} stage=${context.stage}`,
          errorMessage(result.error),
          skippedAfterTemplateRetry ? "attempt" : "stopped"
        );
        if (skippedAfterTemplateRetry) diagnostics.skippedEffect(job + 1, photo.id);
        recordFailure(message);
      }
      if (result.error !== result.photoError) {
        addLog(
          `[export] ${workerContext} stage=${context.stage} photo=${photo.name} recovery_error=${errorMessage(result.error)}`
        );
      }
      const retirementReason = result.workerRetired
        ? isProjectRuntimeLoss(result.photoError) || isProjectRuntimeLoss(result.error)
          ? "shared_android_runtime_loss"
          : result.error !== result.photoError
            ? `recovery_failed:${errorMessage(result.error)}`
            : context.hostStored
              ? "unconfirmed_export_preserved"
              : `photo_failed:${errorMessage(result.photoError)}`
        : "session_restored_for_next_photo";
      addLog(
        `[worker] worker_id=${worker} photo=${photo.name} retired=${result.workerRetired} retirement_reason=${retirementReason}`
      );
      pendingIds.delete(photo.id);
      return !result.workerRetired && !runtimeFailed && !signal.aborted;
    } finally {
      activePhotos.delete(worker);
      updateProcessingPhotos();
      reportActiveWorkers(--activeWorkers);
    }
  };

  const runPendingPhotos = async () => {
    const jobs = targets
      .map((photo, job) => ({ photo, job }))
      .filter(({ photo }) => pendingIds.has(photo.id));
    const processQueue = createWorkerQueue(jobs.length, () => signal.aborted || runtimeFailed);
    const workerResults = await Promise.allSettled(
      preparedWorkers.map((worker) =>
        runQueuedWorker(worker, processQueue, (id, index) => {
          const { photo, job } = jobs[index];
          return processPhoto(id, job, photo);
        })
      )
    );
    for (const result of workerResults) {
      if (result.status === "rejected") {
        workerCrashed = true;
        recordFailure(`Ошибка обработчика: ${errorMessage(result.reason)}`);
      }
    }
  };
  const finishWorker = async (worker: number) => {
    if (finishedWorkers.has(worker)) return;
    diagnostics.note(`worker=${worker} finish=started`);
    finishedWorkers.add(worker);
    try {
      const detail = await finishMeituProjectBatch(worker);
      diagnostics.note(`worker=${worker} finish=ok`);
      addLog(`Обработчик ${worker + 1} завершён: ${detail}`);
    } catch (error) {
      sessionFinalizeFailed = true;
      recordFailure(
        `Не удалось завершить сессию Meitu: ${errorMessage(error)}`,
        "worker=" + worker + " finish",
        "finalization"
      );
    }
  };

  const cancelScopedRun = () => {
    void cancelMeituReplay({ runId: animationRunId }).catch((error: unknown) =>
      addLog(`[project] cancel: ${errorMessage(error)}`)
    );
  };
  if (templates) signal.addEventListener("abort", cancelScopedRun, { once: true });
  try {
    const workerIds = globalWorkerIds;
    setProcessing(
      true,
      { stage: "Запуск Meitu…", percent: 2, etaSeconds: 0 },
      targetIds[0],
      { current: 0, total, estimatedEndAt },
      targetIds.slice(workerLimit),
      targetIds.slice(0, workerLimit)
    );
    if (!signal.aborted) {
      try {
        diagnostics.note("preparation=reserve-started");
        await reserveAndroidAnimationBatch(animationRunId);
        animationReserved = true;
        startedWorkers.push(...workerIds);
        diagnostics.note("preparation=android-started");
        const preparation = await prepareMeituProjectBatch(workerIds, animationRunId, true);
        preparation.forEach(addLog);
        rememberWorkerContexts(preparation);
        preparedWorkers = preparedProjectWorkers(workerIds, preparation);
        for (const worker of workerIds) {
          if (diagnostics) {
            diagnostics.workers[worker].preparation = preparedWorkers.includes(worker)
              ? "ready"
              : "failed";
          }
          if (!preparedWorkers.includes(worker)) {
            recordFailure(
              preparation.find((line) => line.startsWith(`worker_failed=${worker} `)) ??
                `Не запустился обработчик ${worker + 1}`
            );
          }
        }
        diagnostics.note(`preparation=finished ready_workers=${preparedWorkers.length}`);
      } catch (error) {
        diagnostics?.workers.forEach((worker) => {
          worker.preparation = "failed";
        });
        recordFailure(`Не запустился обработчик: ${errorMessage(error)}`);
      }
    }

    // Independent per-worker pipelines: each worker opens its first queued
    // photo concurrently and starts replaying as soon as its own editor is
    // ready — no global first-open barrier. Workers that exhaust their queue
    // or fail stop processing jobs but keep their Android sessions until the
    // final sequential teardown below.
    await runPendingPhotos();
    const canRecover = () =>
      workerLimit === 1 &&
      preparedWorkers.includes(0) &&
      runtimeFailed &&
      !runtimeResumeBlocked &&
      !signal.aborted &&
      (pendingIds.size > 0 || pendingConfirmation !== undefined);
    while (canRecover()) {
      if (runtimeRecoveryAttempts >= MAX_RUNTIME_RECOVERY_ATTEMPTS) {
        recordFailure("Android отключился. Попытки восстановления исчерпаны.");
        break;
      }
      const attempt = ++runtimeRecoveryAttempts;
      setProgress({
        stage: "Восстановление WSA",
        percent: Math.floor((100 * saved) / total),
        etaSeconds: 0,
        determinate: false,
      });
      if (!templates) signal.addEventListener("abort", cancelScopedRun, { once: true });
      diagnostics.note(
        `runtime_recovery=started attempt=${attempt}/${MAX_RUNTIME_RECOVERY_ATTEMPTS}`
      );
      addLog(`[WSA recovery] attempt=${attempt}/${MAX_RUNTIME_RECOVERY_ATTEMPTS}`);
      try {
        const recovery = await recoverMeituProjectRuntime(
          animationRunId,
          pendingConfirmation?.path,
          requireNoExportProof || undefined
        );
        if (requireNoExportProof && recovery.retrySafeAfterSave !== true)
          throw new Error("Журнал не подтвердил отсутствие новой фотографии после сохранения.");
        requireNoExportProof = false;
        const { messages } = recovery;
        if (pendingConfirmation) {
          if (recovery.reconciledHostPath !== pendingConfirmation.path)
            throw new Error("Android не подтвердил точный путь сохранённого фото.");
          confirmedExports++;
          if (diagnostics) diagnostics.workers[pendingConfirmation.worker].confirmed++;
          pendingConfirmation = undefined;
        }
        if (signal.aborted) {
          diagnostics.note("runtime_recovery=cancelled attempt=" + attempt);
          break;
        }
        if (!preparedProjectWorkers([0], messages).length)
          throw new Error("Android не подтвердил готовность дисплея после восстановления.");
        messages.forEach(addLog);
        rememberWorkerContexts(messages);
        workerOpenCounts.clear();
        runtimeFailed = false;
        diagnostics.note(`runtime_recovery=display-ready attempt=${attempt}`);
      } catch (error) {
        if (signal.aborted) {
          diagnostics.note("runtime_recovery=cancelled attempt=" + attempt);
          break;
        }
        const reason = errorMessage(error);
        diagnostics.failure(`runtime_recovery attempt=${attempt}`, reason);
        addLog(`[WSA recovery] attempt=${attempt} failed: ${reason}`);
        if (isRetryableRuntimeRecovery(error) && attempt < MAX_RUNTIME_RECOVERY_ATTEMPTS) continue;
        recordFailure(
          `[WSA recovery] Не удалось восстановить Android (${attempt}/${MAX_RUNTIME_RECOVERY_ATTEMPTS}): ${reason}`
        );
        break;
      } finally {
        if (!templates) signal.removeEventListener("abort", cancelScopedRun);
      }
      await runPendingPhotos();
    }
    if (pendingConfirmation)
      recordFailure("Сохранённое фото не подтверждено и не будет обработано повторно.");
    if (signal.aborted && requireNoExportProof)
      recordFailure("Сохранение не подтверждено. Повторный экспорт не выполнялся.");
    if (signal.aborted && !runtimeResumeBlocked && !pendingConfirmation && !requireNoExportProof)
      runtimeFailed = false;
  } catch (error) {
    queueCrashed = true;
    diagnostics.failure("queue", errorMessage(error), "stopped");
    throw error;
  } finally {
    signal.removeEventListener("abort", cancelScopedRun);
    try {
      if (animationReserved) {
        for (const worker of startedWorkers.reverse()) {
          await finishWorker(worker);
        }
        // Global processing-run boundary (after every worker promise has
        // settled): coordinated Android storage teardown, sequentially per
        // participating profile with one MediaStore query per profile. Runs on
        // success, cancellation and partial failure; unconfirmed exports and
        // unresolved journal entries are preserved by the backend.
        const deferredCleanupStarted = performance.now();
        try {
          const participants = preparedWorkers.length ? preparedWorkers : globalWorkerIds;
          diagnostics.note("cleanup=started");
          const reports = await cleanupMeituProjectStorage(participants);
          for (const { prefetch } of reports) {
            if (prefetch) addLog(prefetchLog(prefetch));
          }
          const scheduled = reports.reduce((sum, report) => sum + report.scheduled, 0);
          const deleted = reports.reduce((sum, report) => sum + report.deleted, 0);
          const failed = reports.reduce((sum, report) => sum + report.failed, 0);
          const mediaPending = reports.reduce((sum, report) => sum + report.mediaPending, 0);
          diagnostics.note(
            `cleanup=finished scheduled=${scheduled} deleted=${deleted} failed=${failed} media_pending=${mediaPending}`
          );
          addLog(
            `Отложенная очистка Android: запланировано ${scheduled}, удалено ${deleted}, ` +
              `не удалено ${failed}` +
              (mediaPending ? `, MediaStore ожидает ${mediaPending}` : "") +
              ` (${Math.round(performance.now() - deferredCleanupStarted)} мс)`
          );
          if (failed > 0)
            addLog(
              "Отложенная очистка Android: есть неудачные удаления — они сохранены в журнале восстановления"
            );
        } catch (error) {
          sessionFinalizeFailed = true;
          diagnostics.failure("cleanup", errorMessage(error), "finalization");
          addLog(`Отложенная очистка Android не выполнена: ${errorMessage(error)}`);
        }
      }
    } finally {
      if (animationReserved) {
        try {
          diagnostics.note("animation_restore=started");
          await finishAndroidAnimationBatch(animationRunId);
          diagnostics.note("animation_restore=ok_no_pending_journal");
        } catch (error) {
          restoreFailed = true;
          recordFailure(errorMessage(error), "animation_restore", "finalization");
        }
      }
    }
    addLog(`Время обработки: ${Math.round((performance.now() - startedAt) / 1000)} сек`);
    diagnostics?.finish(
      saved,
      failures.length,
      signal.aborted && saved < total,
      performance.now() - startedAt
    );
    if (!(await diagnostics.flush(1000))) {
      addLog("Запись отчёта на диск не подтверждена. Скопируйте диагностику до закрытия Apricot.");
    }
    setProcessing(false);
    const queueReason: ProcessingNotificationReason | undefined = runtimeFailed
      ? "androidDisconnected"
      : sessionFinalizeFailed
        ? "sessionFinalizeFailed"
        : saved > confirmedExports
          ? "unconfirmedExports"
          : queueCrashed ||
              (!signal.aborted &&
                (preparedWorkers.length === 0 || pendingIds.size > 0 || workerCrashed))
            ? "queueFailed"
            : undefined;
    void notifyProcessingTerminal({
      runId: animationRunId,
      kind: "project",
      label: project.name,
      successful: confirmedExports,
      failed: failedPhotos,
      total,
      elapsedMs: Math.round(performance.now() - startedAt),
      outcome: queueReason
        ? "critical"
        : signal.aborted && confirmedExports < total
          ? "cancelled"
          : "finished",
      reason: queueReason,
      restoreFailed,
    });
  }
  return { total, saved, failures, restoreFailed, cancelled: signal.aborted && saved < total };
}
