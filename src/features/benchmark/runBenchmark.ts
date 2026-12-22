import { sourceForJob, validTemplateBatch } from "@features/benchmark/benchmarkInputs";
import { timingSummary } from "@features/benchmark/benchmarkStats";
import { enabledSteps, type NamedMacro } from "@features/meitu/macroModel";
import { classifyExportJobFailure } from "@features/project-macros/exportOutcome";
import { openProjectPhotoWithRecovery } from "@features/project-macros/openProjectPhotoWithRecovery";
import {
  nextPrefetchJob,
  prefetchJobs,
  prefetchLog,
  prefetchSummary,
} from "@features/project-macros/prefetchPipeline";
import {
  isProjectRuntimeLoss,
  isRetryableRuntimeRecovery,
  MAX_RUNTIME_RECOVERY_ATTEMPTS,
} from "@features/project-macros/projectExportRecovery";
import {
  createWorkerQueue,
  preparedProjectWorkers,
  runQueuedWorker,
} from "@features/project-macros/workerQueue";
import {
  applyMeituTemplate,
  type BenchmarkTelemetry,
  cancelMeituReplay,
  cleanupMeituProjectStorage,
  confirmMeituProjectExport,
  type DeferredCleanupReport,
  finishAndroidAnimationBatch,
  finishMeituProjectBatch,
  MAX_MEITU_WORKERS,
  type MeituBenchmarkInputs,
  type MeituMacroStep,
  type MeituPhotoPrefetch,
  type MeituTemplateNavigationStage,
  type MeituTemplateProbe,
  notifyProcessingTerminal,
  openMeituBenchmarkPhoto,
  prepareMeituProjectBatch,
  type ProcessingNotificationReason,
  recoverMeituProjectRuntime,
  releaseMeituBenchmarkInputs,
  type ReplayInputDispatch,
  replayMeituMacro,
  type ReplayStepProgress,
  reserveAndroidAnimationBatch,
  saveMeituPhoto,
  startBenchmarkTelemetry,
  stopBenchmarkTelemetry,
  storeBenchmarkExport,
  type TemplateApplication,
} from "@shared/lib/tauri";

import { useEditorStore } from "@/store/useEditorStore";

export interface BenchmarkRunResult {
  workers: number;
  photos: number;
  completed: number;
  confirmedExports: number;
  failures: string[];
  cancelled: boolean;
  restoreFailed?: boolean;
  resultPaths: string[];
}

export type BenchmarkWorkerStage =
  | "preparing"
  | "opening"
  | "ready"
  | "running"
  | "exporting"
  | "confirming"
  | "completed"
  | "cleanupPending"
  | "failed"
  | "cancelled";

export interface BenchmarkWorkerState {
  runId: string;
  worker: number;
  inputs?: { index: number; dispatch: ReplayInputDispatch; receivedAt?: number }[];
  waiting?: ReplayStepProgress | null;
  job: number | null;
  completedPhotos: number;
  stage: BenchmarkWorkerStage;
  templatePhase?: MeituTemplateNavigationStage | null;
  actionIndex: number;
  actionTotal: number;
  actionType: string;
  actionName: string;
  startedAt: number | null;
  finishedAt: number | null;
  error: string | null;
  resultPath: string | null;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function actionLabel(step: MeituMacroStep): { type: string; name: string } {
  return step.type === "swipe"
    ? {
        type: "swipe",
        name: `Свайп (${Math.round(step.x * 100) / 100}, ${Math.round(step.y * 100) / 100}) → (${Math.round((step.x2 ?? 0) * 100) / 100}, ${Math.round((step.y2 ?? 0) * 100) / 100})`,
      }
    : {
        type: "tap",
        name: `Тап (${Math.round(step.x * 100) / 100}, ${Math.round(step.y * 100) / 100})`,
      };
}

export type BenchmarkTarget =
  | { kind: "scenario"; scenario: NamedMacro }
  | { kind: "templateProbe"; meituName: string; distinct?: MeituBenchmarkInputs };

export async function runBenchmark(
  target: BenchmarkTarget,
  referencePaths: string[],
  workerCount: number,
  photoCount: number,
  signal: AbortSignal,
  reportActiveWorkers: (count: number) => void,
  reportWorkerStates?: (states: BenchmarkWorkerState[]) => void,
  monitoring = true,
  reportTelemetry?: (telemetry: BenchmarkTelemetry | null) => void,
  reportText?: (report: string) => void
): Promise<BenchmarkRunResult> {
  const { isProcessing, isUpdatingPhotos, setProcessing, addLog } = useEditorStore.getState();
  if (isProcessing || isUpdatingPhotos) {
    throw new Error("Сейчас нельзя запустить замер: идёт обработка или запись сценария.");
  }
  const isTemplateProbe = target.kind === "templateProbe";
  const templateName = target.kind === "scenario" ? undefined : target.meituName;
  const distinct = isTemplateProbe ? target.distinct : undefined;
  const scenario = isTemplateProbe ? null : target.scenario;
  if (
    isTemplateProbe &&
    (!target.meituName.trim() ||
      new TextEncoder().encode(target.meituName).length > 1024 ||
      !(distinct
        ? workerCount === 1 && photoCount === 4 && distinct.inputs.length === 4
        : validTemplateBatch(workerCount, photoCount, referencePaths.length)))
  ) {
    throw new Error("Проверьте число воркеров, исходные фото и имя шаблона.");
  }
  const steps = scenario ? enabledSteps(scenario) : [];
  if (scenario && (!steps.length || steps.length > 200)) {
    throw new Error(`«${scenario.name}»: нужно от 1 до 200 включённых действий.`);
  }
  if (scenario && (!scenario.width || !scenario.height)) {
    throw new Error(`«${scenario.name}»: запишите сценарий в редакторе.`);
  }
  const totalPhotos = Math.min(100, Math.max(1, Math.floor(photoCount) || 1));
  if (!referencePaths.length) throw new Error("Не выбрано ни одного исходного фото.");
  // Job n opens jobSources[n]: distinct inputs cycle across jobs, so with one
  // input every job opens the same reference (single-reference mode).
  const jobSources = Array.from({ length: totalPhotos }, (_, job) =>
    sourceForJob(referencePaths, job)
  );
  const jobInputNames = new Map<number, string>();
  const workerLimit = Math.min(
    Math.max(1, Math.floor(workerCount) || 1),
    MAX_MEITU_WORKERS,
    totalPhotos
  );
  const runId = `run-${Date.now().toString(36)}`;
  const prefetchEnabled = isTemplateProbe && workerLimit === 1 && totalPhotos > 1;
  const plannedPrefetchJobs = prefetchEnabled
    ? prefetchJobs(
        runId,
        jobSources.map((path, job) => {
          const input = distinct?.inputs[job];
          return input && distinct
            ? {
                photoId: input.id,
                path: "",
                benchmarkInput: {
                  selectionId: distinct.selectionId,
                  runId,
                  inputId: input.id,
                  job,
                },
              }
            : { photoId: `reference-${referencePaths.indexOf(path)}`, path };
        })
      )
    : [];
  const prefetchReports: MeituPhotoPrefetch[] = [];
  const openedPrefetchReports: MeituPhotoPrefetch[] = [];
  const recordPrefetch = (report: MeituPhotoPrefetch | undefined, atOpen: boolean) => {
    if (!report) return;
    if (atOpen) openedPrefetchReports.push(report);
    prefetchReports.push(report);
    addLog(prefetchLog(report));
  };
  const snapshot = { steps, width: scenario?.width ?? 0, height: scenario?.height ?? 0 };
  const templateProbes: (MeituTemplateProbe & { application: TemplateApplication })[] = [];
  const jobTimings: string[] = [];
  const runStarted = performance.now();
  const timings = new Map<number, Record<string, number[]>>();
  const actionStarts = new Map<string, number>();
  const actionTimes = new Map<number, number[]>();
  const actionParts = new Map<number, { input: number[]; delay: number[]; frame: number[] }>();
  const warnings: string[] = [];
  const runtimeRecoveryLog: string[] = [];
  let finalTelemetry: BenchmarkTelemetry | null = null;
  const record = (worker: number, stage: string, elapsed: number) => {
    const values = timings.get(worker) ?? {};
    (values[stage] ??= []).push(elapsed);
    timings.set(worker, values);
  };
  const startedWorkers: number[] = [];
  let animationReserved = false;
  let restoreFailed = false;
  let confirmedExports = 0;
  let queueCrashed = false;
  let deferredCleanupFailed = false;
  const finishFailures = new Set<number>();
  // Hoisted for the global run boundary in the finally block.
  let preparedWorkers: number[] = [];
  const globalWorkerIds = Array.from({ length: workerLimit }, (_, worker) => worker);
  const finishedWorkers = new Set<number>();
  const failures: string[] = [];
  const resultPaths: string[] = [];
  let completed = 0;
  let failedExports = 0;
  let failedPhotos = 0;
  let activeWorkers = 0;
  let runtimeFailed = false;
  let runtimeResumeBlocked = false;
  let requireNoExportProof = false;
  let pendingConfirmation: { worker: number; job: number; path: string; error: string } | undefined;
  const pendingRuntimeJobs = new Set(Array.from({ length: totalPhotos }, (_, job) => job));
  const warmWorkers = new Set<number>();
  const canResumeRuntime = isTemplateProbe && !distinct;
  let runtimeRecoveryAttempts = 0;
  const workerCompleted = new Map<number, number>();
  const workerRecoveries = new Map<number, string[]>();
  // Phase 5.5 accounting: explicit warm counters, recovery outcomes and the
  // distinct inputs the run actually opened.
  let warmOpenings = 0;
  let successfulWarmExports = 0;
  const distinctInputs = new Set<string>();
  const pendingCleanups: { worker: number; job: number; error: string }[] = [];
  let deferredCleanups: DeferredCleanupReport[] = [];
  const recoveryOutcomes: { worker: number; reason: string; succeeded: boolean }[] = [];

  // Per-worker state keyed by run ID + worker ID. Every patch merges into the
  // worker's own record, so one worker's progress never overwrites another's.
  const workerStates = new Map<number, BenchmarkWorkerState>();
  const reportWorkers = () => reportWorkerStates?.([...workerStates.values()]);
  const setWorkerState = (worker: number, patch: Partial<BenchmarkWorkerState>): void => {
    const current = workerStates.get(worker) ?? {
      runId,
      worker,
      job: null,
      completedPhotos: 0,
      stage: "preparing" as BenchmarkWorkerStage,
      actionIndex: 0,
      actionTotal: steps.length,
      actionType: "",
      actionName: "",
      startedAt: null,
      finishedAt: null,
      error: null,
      resultPath: null,
    };
    workerStates.set(worker, { ...current, ...patch, runId, worker });
    reportWorkers();
  };

  const onAbort = () => {
    for (const [worker, state] of workerStates) {
      workerStates.set(worker, { ...state, inputs: [], waiting: null });
    }
    reportWorkers();
    // Pass the run ID so a cancel that lands before a worker registers its
    // replay is remembered and rejects that replay instead of being lost.
    void cancelMeituReplay({ runId }).catch((error: unknown) =>
      addLog(`Не удалось отменить воспроизведение: ${errorMessage(error)}`)
    );
  };
  signal.addEventListener("abort", onAbort);

  const setStage = (stage: string, percent: number) =>
    setProcessing(true, { stage, percent, etaSeconds: 0, determinate: percent > 0 });

  const markCancelled = (worker: number) =>
    setWorkerState(worker, { stage: "cancelled", finishedAt: Date.now() });
  const finishWorker = async (worker: number) => {
    if (finishedWorkers.has(worker)) return;
    finishedWorkers.add(worker);
    const cleanupStarted = performance.now();
    try {
      addLog(`Обработчик ${worker + 1} завершён: ${await finishMeituProjectBatch(worker)}`);
      finishFailures.delete(worker);
    } catch (error) {
      finishFailures.add(worker);
      failures.push(`Не удалось завершить сессию Meitu: ${errorMessage(error)}`);
    } finally {
      record(worker, "cleanup", performance.now() - cleanupStarted);
    }
  };

  try {
    // Start sampling before batch preparation; telemetry failures never fail
    // the run itself. One shared sampler covers all workers.
    try {
      reportTelemetry?.(null);
      await startBenchmarkTelemetry(workerLimit, monitoring);
    } catch (telemetryError: unknown) {
      warnings.push(`Телеметрия: ${errorMessage(telemetryError)}`);
      addLog(`Телеметрия замера недоступна: ${errorMessage(telemetryError)}`);
    }
    setStage("Подготовка воркеров…", 2);
    const workerIds = globalWorkerIds;
    if (signal.aborted) {
      workerIds.forEach(markCancelled);
      return {
        workers: workerLimit,
        photos: totalPhotos,
        completed,
        confirmedExports,
        failures,
        cancelled: true,
        resultPaths,
      };
    }
    workerIds.forEach((worker) =>
      setWorkerState(worker, { stage: "preparing", startedAt: Date.now() })
    );
    const preparationStarted = performance.now();
    try {
      await reserveAndroidAnimationBatch(runId);
      animationReserved = true;
      startedWorkers.push(...workerIds);
      const preparation = await prepareMeituProjectBatch(workerIds, runId);
      runtimeRecoveryLog.push(...preparation.filter((line) => line.startsWith("[WSA recovery]")));
      preparation.forEach(addLog);
      preparedWorkers = workerIds;
    } catch (error) {
      failures.push(`Не запустился обработчик: ${errorMessage(error)}`);
      workerIds.forEach((worker) =>
        setWorkerState(worker, {
          stage: "failed",
          finishedAt: Date.now(),
          error: errorMessage(error),
        })
      );
    }
    workerIds.forEach((worker) =>
      record(worker, "preparation", performance.now() - preparationStarted)
    );

    // Independent per-worker pipelines: each worker opens its photo, waits
    // only for its own editor readiness, then replays and exports. No global
    // opened/ready barrier — a ready worker starts replaying immediately.
    setStage(
      templateName === undefined
        ? `Выполнение сценария: воркеров ${preparedWorkers.length}…`
        : "Проверка шаблона Meitu:",
      40
    );

    const processJob = async (worker: number, job: number): Promise<boolean> => {
      const jobStarted = performance.now();
      const phases: string[] = [];
      const phase = (stage: string, elapsed: number) => {
        phases.push(`${stage}=${Math.round(elapsed)}`);
        record(worker, stage, elapsed);
      };
      reportActiveWorkers(++activeWorkers);
      let exportStartedForJob = false;
      let waitingOnAndroidSave = false;
      let persistedHostPath: string | undefined;
      let activeStage = "opening including readiness";
      let activeStageStarted = performance.now();
      let recoveredBeforeOpen = 0;
      // Set once the host output for THIS job is stored: everything before it
      // can fail the photo, everything after it only delays cleanup.
      let hostStored = false;
      try {
        if (signal.aborted) {
          markCancelled(worker);
          return false;
        }
        setWorkerState(worker, {
          stage: "opening",
          templatePhase: null,
          inputs: [],
          waiting: null,
          job: job + 1,
          startedAt: Date.now(),
          finishedAt: null,
          error: null,
        });
        const openingStarted = performance.now();
        const warm = warmWorkers.has(worker);
        let restarted = false;
        recoveredBeforeOpen = recoveryOutcomes.length;
        const sourcePath = jobSources[job];
        distinctInputs.add(distinct?.inputs[job].id ?? sourcePath);
        jobInputNames.set(job, sourcePath);
        const opened = distinct
          ? await openMeituBenchmarkPhoto(
              distinct.selectionId,
              runId,
              distinct.inputs[job].id,
              job,
              plannedPrefetchJobs[job]
            )
          : await openProjectPhotoWithRecovery(
              sourcePath,
              worker,
              warm,
              signal,
              (reason, detail) => {
                restarted = true;
                const reasons = workerRecoveries.get(worker) ?? [];
                reasons.push(reason);
                workerRecoveries.set(worker, reasons);
                recoveryOutcomes.push({ worker, reason, succeeded: false });
                warnings.push(
                  `Воркер ${worker + 1}: восстановление после ошибки открытия: ${reason}`
                );
                addLog(
                  isTemplateProbe && workerLimit === 1 && worker === 0
                    ? `[benchmark.open] job_id=${job + 1} recovery=${reason}: ${detail}`
                    : detail
                );
              },
              {
                prefetchJob: plannedPrefetchJobs[job],
                benchmarkJobId:
                  isTemplateProbe && workerLimit === 1 && worker === 0 ? job + 1 : undefined,
                benchmarkWarmObservation:
                  isTemplateProbe && workerLimit === 1 && worker === 0 && warm,
                benchmarkColdObservation:
                  isTemplateProbe &&
                  workerLimit === 1 &&
                  worker === 0 &&
                  job === 0 &&
                  !warm &&
                  monitoring &&
                  referencePaths.length === 1,
              }
            );
        // The open (possibly retried after recovery) completed successfully.
        for (let i = recoveredBeforeOpen; i < recoveryOutcomes.length; i++)
          recoveryOutcomes[i].succeeded = true;
        const openingKind = warm && !restarted ? "warm" : "cold";
        if (openingKind === "warm") warmOpenings++;
        phase(`${openingKind} opening`, performance.now() - openingStarted);
        if (opened.readinessMs !== null) phase(`${openingKind} readiness`, opened.readinessMs);
        opened.logs.forEach(addLog);
        recordPrefetch(opened.prefetch, true);
        if (signal.aborted) {
          markCancelled(worker);
          return false;
        }
        setWorkerState(worker, { stage: "ready" });
        const prefetchNext = nextPrefetchJob(plannedPrefetchJobs, job, signal.aborted);
        if (isTemplateProbe) {
          activeStage = "template application";
          activeStageStarted = performance.now();
          setWorkerState(worker, { stage: "running", templatePhase: "openingRetouch" });
          const probe = await applyMeituTemplate(
            target.meituName,
            runId,
            worker,
            job + 1,
            (progress) => {
              const current = workerStates.get(worker);
              if (
                signal.aborted ||
                current?.runId !== runId ||
                current.job !== job + 1 ||
                current.stage !== "running"
              ) {
                return;
              }
              if (progress.kind === "stage") {
                setWorkerState(worker, { templatePhase: progress.stage });
              } else {
                setWorkerState(worker, {
                  inputs: [
                    ...(current.inputs ?? []).slice(-3),
                    {
                      index: progress.attempt - 1,
                      receivedAt: Date.now(),
                      dispatch: {
                        id: progress.id,
                        type: "tap",
                        x: progress.x,
                        y: progress.y,
                        x2: null,
                        y2: null,
                        durationMs: 0,
                        retryIndex: progress.attempt - 1,
                      },
                    },
                  ],
                });
              }
            },
            prefetchNext
          );
          if (signal.aborted) {
            markCancelled(worker);
            return false;
          }
          const probeMs = performance.now() - activeStageStarted;
          phase(activeStage, probeMs);
          if (!probe.application)
            throw new Error("Применение шаблона не подтверждено. Экспорт не запущен.");
          templateProbes.push({ ...probe, application: probe.application });
          const { baselineMs, markerMs, settledMs } = probe.application;
          phases.push(
            `baseline=${baselineMs}`,
            `marker=${markerMs}`,
            `settle=${settledMs}`,
            `navigation and overhead=${Math.max(0, Math.round(probeMs - baselineMs - markerMs - settledMs))}`
          );
        } else {
          setWorkerState(worker, { stage: "running", actionIndex: 0 });
          const replayStarted = performance.now();
          activeStage = "replay";
          activeStageStarted = replayStarted;
          await replayMeituMacro(snapshot.steps, snapshot.width, snapshot.height, {
            projectWorker: worker,
            runId,
            onStep: (progress) => {
              // Ignore stale events from a previous run or another worker.
              if (signal.aborted || progress.runId !== runId || progress.projectWorker !== worker)
                return;
              const current = workerStates.get(worker);
              if (current?.stage !== "running" || current.job !== job + 1) return;
              const key = `${worker}:${progress.index}`;
              if (!progress.completed) {
                if (!actionStarts.has(key)) actionStarts.set(key, performance.now());
              } else {
                if (
                  progress.inputMs !== null &&
                  progress.delayMs !== null &&
                  progress.frameWaitMs !== null
                ) {
                  const parts = actionParts.get(progress.index) ?? {
                    input: [],
                    delay: [],
                    frame: [],
                  };
                  parts.input.push(progress.inputMs);
                  parts.delay.push(progress.delayMs);
                  parts.frame.push(progress.frameWaitMs);
                  actionParts.set(progress.index, parts);
                }
                const started = actionStarts.get(key);
                if (started !== undefined) {
                  const values = actionTimes.get(progress.index) ?? [];
                  values.push(performance.now() - started);
                  actionTimes.set(progress.index, values);
                  actionStarts.delete(key);
                }
              }
              const step = snapshot.steps[progress.index];
              if (!step) return;
              const label = actionLabel(step);
              setWorkerState(worker, {
                stage: "running",
                actionIndex: progress.index + 1,
                actionType: label.type,
                actionName: label.name,
                inputs: progress.dispatch
                  ? [
                      ...(current.inputs ?? []),
                      { index: progress.index, dispatch: progress.dispatch },
                    ]
                  : current.inputs,
                waiting: progress.completed ? null : progress.wait ? progress : current.waiting,
              });
            },
          });
          phase(activeStage, performance.now() - replayStarted);
        }
        if (signal.aborted) {
          markCancelled(worker);
          return false;
        }
        setWorkerState(worker, { stage: "exporting" });
        const exportStarted = performance.now();
        exportStartedForJob = true;
        activeStage = "export";
        activeStageStarted = exportStarted;
        waitingOnAndroidSave = true;
        const exported = await saveMeituPhoto(true, worker);
        waitingOnAndroidSave = false;
        phases.push(`save and transfer=${Math.round(performance.now() - exportStarted)}`);
        exported.logs.forEach(addLog);
        if (!exported.processedPath) throw new Error("Meitu не вернула сохранённое фото.");
        // Once export produced a photo, always finish storing and confirming
        // it, even if cancellation arrives: a stored export must never be
        // discarded or left unconfirmed on the Android side. From the store
        // onwards the photo counts as a success exactly once, regardless of
        // what Android cleanup does.
        const storeStarted = performance.now();
        const stored = await storeBenchmarkExport(exported.processedPath, runId, worker, job + 1);
        phases.push(`store=${Math.round(performance.now() - storeStarted)}`);
        persistedHostPath = stored;
        resultPaths.push(stored);
        hostStored = true;
        pendingRuntimeJobs.delete(job);
        warmWorkers.add(worker);
        completed++;
        if (openingKind === "warm") successfulWarmExports++;
        const count = (workerCompleted.get(worker) ?? 0) + 1;
        workerCompleted.set(worker, count);
        setWorkerState(worker, {
          stage: "completed",
          completedPhotos: count,
          finishedAt: Date.now(),
          resultPath: stored,
          error: null,
        });
        phase("export", performance.now() - exportStarted);
        activeStage = "export confirmation";
        activeStageStarted = performance.now();
        setWorkerState(worker, { stage: "confirming" });
        // hostStored=true lets confirmation treat an absent Android file as
        // successful cleanup after ADB reconnection; hostPath lets the
        // backend verify the stored copy against the recovery journal.
        await confirmMeituProjectExport(worker, true, stored);
        confirmedExports++;
        phase("export confirmation", performance.now() - activeStageStarted);
        setWorkerState(worker, { stage: "completed", finishedAt: Date.now(), error: null });
        return true;
      } catch (error) {
        phase(activeStage, performance.now() - activeStageStarted);
        const detail = errorMessage(error);
        const lostRuntime =
          isProjectRuntimeLoss(error) ||
          (canResumeRuntime &&
            workerLimit > 1 &&
            (detail.includes("ImageReader latest channel closed") ||
              (detail.includes("stage=connect ") &&
                detail.includes("exit=Some(137)") &&
                detail.includes("InvocationTargetException"))));
        if (
          lostRuntime &&
          canResumeRuntime &&
          workerLimit === 1 &&
          persistedHostPath &&
          activeStage === "export confirmation" &&
          !signal.aborted
        ) {
          runtimeFailed = true;
          pendingConfirmation = { worker, job: job + 1, path: persistedHostPath, error: detail };
          return false;
        }
        if (
          lostRuntime &&
          canResumeRuntime &&
          workerLimit === 1 &&
          waitingOnAndroidSave &&
          !signal.aborted
        ) {
          runtimeFailed = true;
          requireNoExportProof = true;
          return false;
        }
        if (exportStartedForJob) runtimeResumeBlocked = true;
        if (lostRuntime) {
          runtimeFailed = true;
          if (canResumeRuntime && !exportStartedForJob && !signal.aborted) {
            runtimeRecoveryLog.push(
              `[WSA recovery] Воркер ${worker + 1}, фото ${job + 1}, этап ${activeStage}: ${detail}`
            );
            return false;
          }
        }
        pendingRuntimeJobs.delete(job);
        const outcome = classifyExportJobFailure(activeStage, hostStored, signal.aborted);
        if (outcome.failedExport) failedExports++;
        if (outcome.countedFailed) failedPhotos++;
        // An open that failed even after recovery marks those recoveries failed.
        if (activeStage === "opening including readiness")
          for (let i = recoveredBeforeOpen; i < recoveryOutcomes.length; i++)
            recoveryOutcomes[i].succeeded = false;
        if (outcome.pendingCleanup) {
          pendingCleanups.push({ worker, job: job + 1, error: errorMessage(error) });
          warnings.push(
            `Воркер ${worker + 1}: фото ${job + 1} сохранено на хосте, подтверждение Android не выполнено: ${errorMessage(error)}`
          );
          addLog(
            `Воркер ${worker + 1}: фото ${job + 1} учтено успешным, очистка Android отложена: ${errorMessage(error)}`
          );
          setWorkerState(worker, {
            stage: "cleanupPending",
            finishedAt: Date.now(),
            error: errorMessage(error),
          });
        } else {
          failures.push(
            `Воркер ${worker + 1}, фото ${job + 1}, этап ${activeStage}: ${errorMessage(error)}`
          );
          setWorkerState(worker, {
            stage: signal.aborted ? "cancelled" : "failed",
            finishedAt: Date.now(),
            error: errorMessage(error),
          });
        }
        // Blocked worker in both cases: a failed job stops the queue, and a
        // stored-but-unconfirmed editor must not be replayed over by the
        // next job.
        return false;
      } finally {
        jobTimings[job] =
          `Job ${job + 1}, worker ${worker + 1}: total=${Math.round(performance.now() - jobStarted)}, ${phases.join(", ")}`;
        reportActiveWorkers(--activeWorkers);
      }
    };
    const runPendingJobs = async () => {
      const jobs = [...pendingRuntimeJobs];
      const runQueue = createWorkerQueue(jobs.length, () => signal.aborted || runtimeFailed);
      const serializeTemplateProbe = isTemplateProbe && workerLimit > 1;
      let templateJobQueue = Promise.resolve();
      const results = await Promise.allSettled(
        preparedWorkers.map((workerId) =>
          runQueuedWorker(workerId, runQueue, (worker, index) => {
            const job = jobs[index];
            if (runtimeFailed || signal.aborted) return Promise.resolve(false);
            if (!serializeTemplateProbe) return processJob(worker, job);
            const queuedAt = performance.now();
            const result = templateJobQueue.then(() => {
              if (runtimeFailed || signal.aborted) return false;
              record(worker, "template job queue", performance.now() - queuedAt);
              return processJob(worker, job);
            });
            templateJobQueue = result.then(
              () => undefined,
              () => undefined
            );
            return result;
          })
        )
      );
      const failure = results.find((result) => result.status === "rejected");
      if (failure) throw failure.reason;
    };
    if (!signal.aborted) await runPendingJobs();
    // Keep distinct jobs out of automatic recovery: their claimed input cursor
    // must not be rewound. Reuse the existing worker round for safe originals.
    const canRecover = () =>
      canResumeRuntime &&
      runtimeFailed &&
      !runtimeResumeBlocked &&
      !signal.aborted &&
      (pendingRuntimeJobs.size > 0 || pendingConfirmation !== undefined);
    while (canRecover()) {
      const limit = workerLimit === 1 ? MAX_RUNTIME_RECOVERY_ATTEMPTS : 1;
      if (runtimeRecoveryAttempts >= limit) {
        failures.push("Android отключился. Попытки восстановления исчерпаны.");
        break;
      }
      const attempt = ++runtimeRecoveryAttempts;
      const recoveryStarted = performance.now();
      runtimeRecoveryLog.push(`[WSA recovery] attempt=${attempt}/${limit}`);
      try {
        let messages: string[];
        if (workerLimit === 1) {
          const recovery = await recoverMeituProjectRuntime(
            runId,
            pendingConfirmation?.path,
            requireNoExportProof || undefined
          );
          if (requireNoExportProof && recovery.retrySafeAfterSave !== true)
            throw new Error("Журнал не подтвердил отсутствие новой фотографии после сохранения.");
          requireNoExportProof = false;
          messages = recovery.messages;
          if (pendingConfirmation) {
            if (recovery.reconciledHostPath !== pendingConfirmation.path)
              throw new Error("Android не подтвердил точный путь сохранённого фото.");
            confirmedExports++;
            setWorkerState(pendingConfirmation.worker, {
              stage: "completed",
              finishedAt: Date.now(),
              error: null,
            });
            pendingConfirmation = undefined;
          }
          if (!preparedProjectWorkers([0], messages).length)
            throw new Error("Android не подтвердил готовность дисплея после восстановления.");
        } else {
          // Preserve the existing multi-worker recovery path for pre-export
          // failures only; the strict runtime IPC is scoped to one worker.
          for (const worker of [...preparedWorkers].reverse()) await finishWorker(worker);
          if (signal.aborted) break;
          for (const worker of preparedWorkers) finishedWorkers.delete(worker);
          messages = await prepareMeituProjectBatch(preparedWorkers, runId);
        }
        runtimeRecoveryLog.push(...messages);
        if (signal.aborted) break;
        warmWorkers.clear();
        runtimeFailed = false;
        runtimeRecoveryLog.push(
          `[WSA recovery] resumed in ${Math.round(performance.now() - recoveryStarted)} ms; pending jobs: ${[...pendingRuntimeJobs].map((job) => job + 1).join(", ")}`
        );
      } catch (error) {
        if (signal.aborted) break;
        const reason = errorMessage(error);
        runtimeRecoveryLog.push(`[WSA recovery] attempt=${attempt} failed: ${reason}`);
        if (workerLimit === 1 && isRetryableRuntimeRecovery(error) && attempt < limit) continue;
        failures.push(
          `[WSA recovery] Не удалось восстановить Android (${attempt}/${limit}): ${reason}`
        );
        break;
      }
      await runPendingJobs();
    }
    if (pendingConfirmation) {
      pendingCleanups.push(pendingConfirmation);
      setWorkerState(pendingConfirmation.worker, {
        stage: "cleanupPending",
        finishedAt: Date.now(),
        error: pendingConfirmation.error,
      });
    }
    if (signal.aborted && requireNoExportProof)
      failures.push("Сохранение не подтверждено. Повторный экспорт не выполнялся.");
    if (signal.aborted && !runtimeResumeBlocked && !pendingConfirmation && !requireNoExportProof)
      runtimeFailed = false;
    if (signal.aborted) {
      for (const worker of preparedWorkers) {
        const state = workerStates.get(worker);
        if (state && !["completed", "cleanupPending", "failed", "cancelled"].includes(state.stage))
          markCancelled(worker);
      }
    }
  } catch (error) {
    queueCrashed = true;
    throw error;
  } finally {
    signal.removeEventListener("abort", onAbort);

    const deferredCleanupStarted = performance.now();
    try {
      if (animationReserved) {
        for (const worker of startedWorkers.reverse()) {
          await finishWorker(worker);
        }
        // Global processing-run boundary: every worker promise has settled (all
        // above finish calls are sequential). Only now may Android storage be
        // cleaned — workers that finished early must not delete anything while
        // others were still processing. Runs on success, cancellation and
        // partial failure; unconfirmed exports and unresolved journal entries
        // are preserved by the backend.
        try {
          const participants = preparedWorkers.length ? preparedWorkers : globalWorkerIds;
          deferredCleanups = await cleanupMeituProjectStorage(participants);
          for (const report of deferredCleanups) {
            recordPrefetch(report.prefetch, false);
            addLog(
              `Отложенная очистка Android (профиль worker ${deferredCleanups.indexOf(report) + 1}): ` +
                `запланировано ${report.scheduled}, удалено ${report.deleted}, ` +
                `не удалено ${report.failed}, MediaStore ожидает ${report.mediaPending} ` +
                `(${Math.round(report.elapsedMs)} мс)`
            );
          }
        } catch (error) {
          deferredCleanupFailed = true;
          warnings.push(`Отложенная очистка Android не выполнена: ${errorMessage(error)}`);
          addLog(`Отложенная очистка Android не выполнена: ${errorMessage(error)}`);
        }
      }
    } finally {
      // The Rust worker/cleanup paths have cancelled and joined any preparation.
      if (distinct) {
        await releaseMeituBenchmarkInputs(distinct.selectionId, runId).catch((error: unknown) =>
          warnings.push(`Не удалось освободить временные копии: ${errorMessage(error)}`)
        );
      }
      if (animationReserved) {
        try {
          await finishAndroidAnimationBatch(runId);
        } catch (error) {
          restoreFailed = true;
          const message = errorMessage(error);
          failures.push(message);
          addLog(message);
        }
      }
    }

    const deferredCleanupElapsedMs = performance.now() - deferredCleanupStarted;
    setProcessing(false);
    // Stop sampling after final cleanup, including cancellation and failures.
    try {
      const summary = await stopBenchmarkTelemetry(completed);
      finalTelemetry = summary;
      reportTelemetry?.(summary);
      addLog(
        `Телеметрия: ${summary.elapsedSeconds.toFixed(0)} с, ` +
          `${summary.completedExports} фото, ${summary.photosPerMinute.toFixed(1)} фото/мин, ` +
          `CPU система ${summary.totalCpuAvg.toFixed(0)}% (пик ${summary.totalCpuPeak.toFixed(0)}%), ` +
          `WSA ${summary.wsaCpuAvg.toFixed(0)}% (пик ${summary.wsaCpuPeak.toFixed(0)}%), ` +
          `Apricot ${summary.apricotCpuAvg.toFixed(0)}% (пик ${summary.apricotCpuPeak.toFixed(0)}%), ` +
          `WSA ОЗУ ${summary.wsaMemoryAvgMb.toFixed(0)} МБ (пик ${summary.wsaMemoryPeakMb.toFixed(0)} МБ)`
      );
    } catch {
      warnings.push("Итоговая телеметрия недоступна");
    }
    const elapsed = (performance.now() - runStarted) / 1000;
    const queueReason: ProcessingNotificationReason | undefined =
      runtimeFailed ||
      (preparedWorkers.length === 0 &&
        failures.some((failure) => failure.includes("Meitu Android runtime lost:")))
        ? "androidDisconnected"
        : finishFailures.size > 0 || deferredCleanupFailed
          ? "sessionFinalizeFailed"
          : completed > confirmedExports
            ? "unconfirmedExports"
            : queueCrashed ||
                (!signal.aborted && (preparedWorkers.length === 0 || pendingRuntimeJobs.size > 0))
              ? "queueFailed"
              : undefined;
    void notifyProcessingTerminal({
      runId,
      kind: "benchmark",
      label: templateName ?? scenario?.name,
      successful: confirmedExports,
      failed: failedPhotos,
      total: totalPhotos,
      elapsedMs: Math.round(elapsed * 1000),
      outcome: queueReason
        ? "critical"
        : signal.aborted && confirmedExports < totalPhotos
          ? "cancelled"
          : "finished",
      reason: queueReason,
      restoreFailed,
    });
    const telemetry = finalTelemetry as BenchmarkTelemetry | null;
    const openingSummary = ["cold opening", "cold readiness", "warm opening", "warm readiness"].map(
      (stage) => {
        const samples = [...timings.values()].flatMap((values) => values[stage] ?? []);
        return `  ${stage}: ${timingSummary(samples)} ms (n=${samples.length})`;
      }
    );
    const recovered = recoveryOutcomes.filter((outcome) => outcome.succeeded).length;
    const failedRecoveries = recoveryOutcomes.length - recovered;
    const warmExportsLine =
      `Warm openings: ${warmOpenings}; successful warm exports: ${successfulWarmExports}; ` +
      `recoveries: ${recoveryOutcomes.length} (succeeded ${recovered}, failed ${failedRecoveries}); ` +
      `distinct input images: ${distinctInputs.size}`;
    // Actual job→source mapping for the jobs that were attempted, grouped by
    // source (job numbers are 1-based to match the report elsewhere).
    const jobsBySource = new Map<string, number[]>();
    for (const [job, source] of jobInputNames) {
      const jobs = jobsBySource.get(source) ?? [];
      jobs.push(job + 1);
      jobsBySource.set(source, jobs);
    }
    const inputAssignmentLines = Array.from(
      jobsBySource,
      ([source, jobs]) => `  ${source}: jobs ${jobs.join(", ")}`
    );
    const cleanupLine = pendingCleanups.length
      ? `Android cleanup pending: ${pendingCleanups.length} (` +
        pendingCleanups
          .map((entry) => `worker ${entry.worker + 1}, photo ${entry.job}`)
          .join("; ") +
        `)`
      : "Android cleanup: all confirmed";
    // Deferred storage cleanup at the global run boundary: scheduled vs
    // failed are reported separately, and its time is part of the total
    // elapsed above (it runs before the elapsed snapshot).
    const deferredScheduled = deferredCleanups.reduce((sum, report) => sum + report.scheduled, 0);
    const deferredDeleted = deferredCleanups.reduce((sum, report) => sum + report.deleted, 0);
    const deferredFailed = deferredCleanups.reduce((sum, report) => sum + report.failed, 0);
    const deferredMediaPending = deferredCleanups.reduce(
      (sum, report) => sum + report.mediaPending,
      0
    );
    const deferredCleanupLine =
      `Deferred Android storage cleanup: scheduled=${deferredScheduled}, ` +
      `deleted=${deferredDeleted}, failed=${deferredFailed}` +
      (deferredMediaPending ? `, MediaStore retry pending=${deferredMediaPending}` : "") +
      ` (${Math.round(deferredCleanupElapsedMs)} ms)` +
      (deferredFailed > 0 ? " — FAILED cleanups are preserved in the recovery journal" : "");
    const prefetch = prefetchSummary(prefetchReports, openedPrefetchReports);
    const lines = [
      `Apricot benchmark ${runId}`,
      `Build base commit: ${import.meta.env?.VITE_APRICOT_COMMIT ?? "unknown"} (working tree may contain changes)`,
      `Workers: ${workerLimit}; photos: ${totalPhotos}; ${scenario ? `scenario: ${scenario.name}` : `template application: ${templateName}`}; monitoring: ${monitoring ? "on" : "off"}`,
      ...templateProbes.map(
        (probe) =>
          `Template visible on display ${probe.displayId}; bounds=${probe.bounds.join(",")}; already applied=${probe.alreadyApplied}. Marker confirmed (${probe.application.markerMs} ms); ROI=${probe.application.roi.join(",")}; delta=${probe.application.meanDelta.toFixed(2)}; baseline=${probe.application.baselineMs} ms; settled=${probe.application.settledMs} ms.`
      ),
      ...resultPaths.map((path) => `Saved benchmark export: ${path}`),
      ...runtimeRecoveryLog,
      warmExportsLine,
      ...(jobInputNames.size ? ["Input assignment (job → source):", ...inputAssignmentLines] : []),
      cleanupLine,
      deferredCleanupLine,
      ...(prefetchEnabled
        ? [
            `Prefetch: prepared=${prefetch.prepared}, reused=${prefetch.reused}, average preparation=${prefetch.preparationMs} ms, average wait=${prefetch.waitMs} ms, actual overlap=${prefetch.overlapMs} ms, fallbacks=${prefetch.fallbacks}, errors=${prefetch.errors}`,
            ...prefetchReports.map(prefetchLog),
          ]
        : []),
      `Elapsed: ${elapsed.toFixed(2)} s; throughput: ${(elapsed ? (completed * 60) / elapsed : 0).toFixed(2)} photos/min; photos: ${completed} successful, ${failedPhotos} failed, ${signal.aborted ? totalPhotos - completed - failedPhotos : 0} cancelled, ${signal.aborted ? 0 : totalPhotos - completed - failedPhotos} unprocessed; export failures: ${failedExports}`,
      telemetry
        ? `CPU avg/peak: system ${telemetry.totalCpuAvg.toFixed(1)}/${telemetry.totalCpuPeak.toFixed(1)}%, WSA ${telemetry.wsaCpuAvg.toFixed(1)}/${telemetry.wsaCpuPeak.toFixed(1)}%, Apricot ${telemetry.apricotCpuAvg.toFixed(1)}/${telemetry.apricotCpuPeak.toFixed(1)}%; WSA RAM avg/peak: ${telemetry.wsaMemoryAvgMb.toFixed(1)}/${telemetry.wsaMemoryPeakMb.toFixed(1)} MB${telemetry.wsaVmDetected ? `; VM RAM avg/peak: ${telemetry.wsaVmMemoryAvgMb?.toFixed(1) ?? "?"}/${telemetry.wsaVmMemoryPeakMb?.toFixed(1) ?? "?"} MB` : " (VM unavailable)"}`
        : "CPU/RAM: unavailable",
      "Opening/readiness (ms, min/avg/max):",
      ...openingSummary,
      "Job timings (ms; opening includes readiness, application includes baseline/marker/settle, export includes save/transfer/store):",
      ...jobTimings.filter(Boolean),
      "Worker timings (ms; opening includes readiness):",
      ...Array.from(
        timings,
        ([worker, values]) =>
          `  ${worker + 1}: ${Object.entries(values)
            .map(([stage, ms]) => `${stage}=${timingSummary(ms)} (n=${ms.length})`)
            .join(", ")}`
      ),
      "Action breakdown (ms, min/avg/max):",
      ...Array.from(
        actionParts,
        ([index, parts]) =>
          `  ${index + 1}: input=${timingSummary(parts.input)} delay=${timingSummary(parts.delay)} frame wait=${timingSummary(parts.frame)}`
      ),
      "Action timings (ms, average across completed workers):",
      ...Array.from(
        actionTimes,
        ([index, values]) =>
          `  ${index + 1}: ${(values.reduce((sum, value) => sum + value, 0) / values.length).toFixed(0)} (n=${values.length})`
      ),
      ...Array.from({ length: workerLimit }, (_, worker) => {
        const count = workerCompleted.get(worker) ?? 0;
        const reasons = workerRecoveries.get(worker) ?? [];
        const outcomes = recoveryOutcomes.filter((outcome) => outcome.worker === worker);
        const recoveryDetail = outcomes.length
          ? outcomes
              .map(
                (outcome) =>
                  `${outcome.reason} → ${outcome.succeeded ? "recovered" : "unrecovered"}`
              )
              .join(" | ")
          : "none";
        return `Worker ${worker + 1}: completed=${count}; reuse=${Math.max(0, count - 1 - reasons.length)}; restarts=${reasons.length}; recovery=${recoveryDetail}`;
      }),
      ...(warnings.length
        ? Array.from(new Set(warnings), (entry) => `Warning: ${entry}`)
        : ["Warnings: none"]),
      ...(failures.length
        ? Array.from(new Set(failures), (entry) => `Error: ${entry}`)
        : ["Errors: none"]),
    ];
    reportText?.(lines.join("\n"));
  }
  return {
    workers: workerLimit,
    photos: totalPhotos,
    completed,
    confirmedExports,
    failures,
    restoreFailed,
    cancelled: signal.aborted,
    resultPaths,
  };
}
