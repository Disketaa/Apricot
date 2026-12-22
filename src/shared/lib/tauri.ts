import type { PhotoItem, Project } from "@shared/types";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface ProjectDiagnosticSnapshot {
  runId: string;
  startedAtMs: number;
  revision: number;
  report: string;
}

export const saveProjectDiagnostic = (snapshot: ProjectDiagnosticSnapshot) =>
  invoke<void>("save_project_diagnostic", { snapshot });

export const readLatestProjectDiagnostic = () =>
  invoke<ProjectDiagnosticSnapshot | null>("read_latest_project_diagnostic");

export type ProcessingNotificationReason =
  "androidDisconnected" | "sessionFinalizeFailed" | "unconfirmedExports" | "queueFailed";

export interface TerminalProcessingSummary {
  runId: string;
  kind: "benchmark" | "project";
  label?: string;
  successful: number;
  failed: number;
  total: number;
  elapsedMs: number;
  outcome: "finished" | "critical" | "cancelled";
  reason?: ProcessingNotificationReason;
  restoreFailed: boolean;
}

// Native delivery is best-effort and must not affect a completed queue.
export const notifyProcessingTerminal = (summary: TerminalProcessingSummary) =>
  invoke<void>("notify_processing_terminal", { summary }).catch(() => undefined);

export const testProcessingNotification = () => loggedInvoke<void>("test_processing_notification");

export interface MeituProgress {
  stage: string;
  percent: number;
  etaSeconds: number;
  determinate?: boolean;
}

export interface PrefetchPhotoRequest {
  queueId: string;
  jobId: number;
  photoId: string;
  path: string;
  benchmarkInput?: {
    selectionId: string;
    runId: string;
    inputId: string;
    job: number;
  };
}

export interface MeituPhotoPrefetch {
  jobId: number;
  preparationStarted: boolean;
  preparationCompleted: boolean;
  preparationFailed: boolean;
  preparationMs: number;
  overlapMs: number;
  waitForPreparedMs: number;
  reusedPrepared: boolean;
  fallbackReason: string | null;
  invalidated: boolean;
}

export interface MeituProcessResult {
  processedPath: string | null;
  logs: string[];
  readinessMs: number | null;
  prefetch?: MeituPhotoPrefetch;
}

export interface MeituAutoParams {
  face: number;
  looks: number;
  concealer: number;
  texture: number;
  filter: number;
}

export interface BridgeStatus {
  adbReady: boolean;
  adbTarget: string;
  adbConnectError: string;
  wsaRunning: boolean;
  meituPid: string;
}

async function loggedInvoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  console.log(`[Apricot][tauri] -> ${command}`, args);
  try {
    const result = await invoke<T>(command, args);
    console.log(`[Apricot][tauri] <- ${command}: ok`);
    return result;
  } catch (error) {
    console.error(`[Apricot][tauri] !! ${command}:`, error);
    throw error;
  }
}

export async function ensureMeituLaunched(): Promise<boolean> {
  return loggedInvoke<boolean>("ensure_meitu_launched");
}

export const MAX_MEITU_WORKERS = 8;
export const openMeituConsent = (projectWorker = 1) =>
  loggedInvoke<void>("open_meitu_consent", { projectWorker });

export async function pickPhotos(): Promise<PhotoItem[]> {
  return invoke<PhotoItem[]>("pick_photos");
}

export async function openPhotoInMeitu(
  path: string,
  params: MeituAutoParams,
  calibration = false,
  captureSessionId?: string
): Promise<MeituProcessResult> {
  return loggedInvoke<MeituProcessResult>("open_photo_in_meitu", {
    path,
    params,
    calibration,
    captureSessionId,
  });
}

export interface MeituBenchmarkInputs {
  selectionId: string;
  inputs: { id: string; name: string }[];
}

export const pickMeituBenchmarkInputs = () =>
  invoke<MeituBenchmarkInputs | null>("pick_meitu_benchmark_inputs");

export const releaseMeituBenchmarkInputs = (selectionId: string, runId: string) =>
  invoke<void>("release_meitu_benchmark_inputs", { selectionId, runId });

export const openMeituBenchmarkPhoto = (
  selectionId: string,
  runId: string,
  inputId: string,
  job: number,
  prefetchJob?: PrefetchPhotoRequest
) =>
  loggedInvoke<MeituProcessResult>("open_photo_in_meitu", {
    path: "",
    projectScenario: true,
    projectWorker: 0,
    benchmarkInput: { selectionId, runId, inputId, job },
    prefetchJob,
  });

export const reserveAndroidAnimationBatch = (session: string) =>
  loggedInvoke<void>("reserve_android_animation_batch", { session });
export const finishAndroidAnimationBatch = (session: string) =>
  loggedInvoke<void>("finish_android_animation_batch", { session });
export const prepareMeituProjectBatch = (
  projectWorkers: number[],
  animationSession: string,
  allowPartial = false
) =>
  loggedInvoke<string[]>("prepare_meitu_project_batch", {
    projectWorkers,
    animationSession,
    allowPartial,
  });
export const confirmMeituProjectExport = (
  projectWorker: number,
  hostStored?: boolean,
  hostPath?: string
) =>
  loggedInvoke<void>("confirm_meitu_project_export", {
    projectWorker,
    hostStored,
    hostPath,
  });
export interface MeituRuntimeRecovery {
  messages: string[];
  reconciledHostPath: string | null;
  retrySafeAfterSave: boolean;
}

export const recoverMeituProjectRuntime = (
  animationSession: string,
  persistedHostPath?: string,
  requireNoExportProof?: boolean
) =>
  loggedInvoke<MeituRuntimeRecovery>("recover_meitu_project_runtime", {
    animationSession,
    persistedHostPath,
    requireNoExportProof,
  });
export const recoverMeituProjectOpen = (projectWorker: number) =>
  loggedInvoke<string>("recover_meitu_project_open", { projectWorker });
export const recoverMeituProjectPhoto = (
  projectWorker: number,
  resetRecovery = false,
  templateRunId?: string
) =>
  loggedInvoke<string>("recover_meitu_project_open", {
    projectWorker,
    photoRetry: true,
    resetRecovery,
    templateRunId,
  });
export const finishMeituProjectBatch = (projectWorker: number) =>
  loggedInvoke<string>("finish_meitu_project_batch", { projectWorker });

export interface DeferredCleanupReport {
  prefetch?: MeituPhotoPrefetch;
  scheduled: number;
  deleted: number;
  failed: number;
  mediaPending: number;
  elapsedMs: number;
}

export const cleanupMeituProjectStorage = (projectWorkers: number[]) =>
  loggedInvoke<DeferredCleanupReport[]>("cleanup_meitu_project_storage", {
    projectWorkers,
  });

export interface ProjectTemplatePhotoIdentity {
  projectId: string;
  photoId: string;
}

export interface ProjectTemplatePhotoRequest extends ProjectTemplatePhotoIdentity {
  runId: string;
  templateNames: string[];
}

export const openProjectPhotoInMeitu = (
  path: string,
  projectWorker: number,
  benchmarkWarmObservation?: boolean,
  benchmarkColdObservation?: boolean,
  benchmarkJobId?: number,
  prefetchJob?: PrefetchPhotoRequest,
  projectTemplate?: ProjectTemplatePhotoRequest
) =>
  loggedInvoke<MeituProcessResult>("open_photo_in_meitu", {
    path,
    projectScenario: true,
    projectWorker,
    benchmarkWarmObservation,
    ...(benchmarkColdObservation ? { benchmarkColdObservation } : {}),
    ...(benchmarkJobId === undefined ? {} : { benchmarkJobId }),
    prefetchJob,
    projectTemplate,
  });

export async function applyMeituAuto(params: MeituAutoParams): Promise<MeituProcessResult> {
  return loggedInvoke<MeituProcessResult>("apply_meitu_auto", { ...params });
}

export interface TemplateApplication {
  baselineMs: number;
  settledMs: number;
  markerMs: number;
  roi: [number, number, number, number];
  meanDelta: number;
}

export interface MeituTemplateProbe {
  displayId: number;
  bounds: [number, number, number, number];
  alreadyApplied: boolean;
  application: TemplateApplication | null;
}

export type MeituTemplateNavigationStage = "openingRetouch" | "openingTemplates" | "applying";
export type MeituTemplateNavigationProgress =
  | { kind: "stage"; stage: MeituTemplateNavigationStage }
  | { kind: "tap"; id: number; attempt: number; x: number; y: number };

export const applyMeituTemplate = (
  templateName: string,
  runId: string,
  workerId = 0,
  jobId?: number,
  onProgress?: (progress: MeituTemplateNavigationProgress) => void,
  prefetchNext?: PrefetchPhotoRequest
) => {
  const navigationProgress = new Channel<MeituTemplateNavigationProgress>(onProgress);
  return loggedInvoke<MeituTemplateProbe>("inspect_meitu_template", {
    templateName,
    runId,
    apply: true,
    workerId,
    jobId,
    navigationProgress,
    prefetchNext,
  });
};

export const applyProjectMeituTemplate = (
  templateName: string,
  runId: string,
  projectTemplatePhoto: ProjectTemplatePhotoIdentity,
  onProgress?: (progress: MeituTemplateNavigationProgress) => void
) =>
  loggedInvoke<MeituTemplateProbe>("inspect_meitu_template", {
    templateName,
    runId,
    projectTemplatePhoto,
    apply: true,
    workerId: 0,
    navigationProgress: new Channel<MeituTemplateNavigationProgress>(onProgress),
  });

export interface ProjectManualMeituRequest {
  sessionId: string;
  projectId: string;
  photoId: string;
}

export const getProjectManualMeituSession = () =>
  invoke<ProjectManualMeituRequest | null>("get_project_manual_meitu_session");

export const openProjectManualMeitu = (request: ProjectManualMeituRequest) =>
  loggedInvoke<void>("open_project_manual_meitu", { request });

export const projectManualMeituIsOpen = (request: ProjectManualMeituRequest) =>
  invoke<boolean>("project_manual_meitu_is_open", { request });

export async function saveProjectManualMeitu(request: ProjectManualMeituRequest) {
  const project = await loggedInvoke<Project | null>("save_project_manual_meitu", { request });
  if (!project) throw new Error("Meitu: результат не сохранён.");
  return project;
}
export const pollProjectManualMeituResult = (request: ProjectManualMeituRequest) =>
  invoke<Project | null>("save_project_manual_meitu", { request, importOnly: true });

export const closeProjectManualMeitu = (request: ProjectManualMeituRequest) =>
  loggedInvoke<void>("close_project_manual_meitu", { request });
export async function saveMeituPhoto(
  projectScenario = false,
  projectWorker?: number
): Promise<MeituProcessResult> {
  return loggedInvoke<MeituProcessResult>("save_meitu_photo", { projectScenario, projectWorker });
}

export const setMeituVisualTrace = (enabled: boolean) =>
  loggedInvoke<void>("set_meitu_visual_trace", { enabled });

export function onMeituProgress(handler: (progress: MeituProgress) => void): Promise<UnlistenFn> {
  return listen<MeituProgress>("meitu://progress", (event) => handler(event.payload));
}

export const openProjectFolder = (projectId: string) =>
  invoke<void>("open_project_folder", { projectId });
export const listProjects = () => invoke<Project[]>("list_projects");
export const createProject = (name: string) => invoke<Project>("create_project", { name });
export const importProjectPhotos = (projectId: string, photos: PhotoItem[]) =>
  invoke<Project>("import_project_photos", { projectId, photos });
export const saveProjectResult = (
  projectId: string,
  photoId: string,
  source: string,
  appliedSignature?: string
) =>
  invoke<Project>("save_project_result", {
    projectId,
    photoId,
    source,
    appliedSignature: appliedSignature ?? null,
  });

export const stopMeitu = () => loggedInvoke<void>("stop_meitu");

// Moves Meitu below Apricot and restores Apricot focus after the editor-ready
// barrier, without minimizing or hiding Meitu (the live capture keeps running).

export const deleteProject = (projectId: string) => invoke<void>("delete_project", { projectId });
export const restoreProjectPhoto = (projectId: string, photoId: string) =>
  invoke<Project>("restore_project_photo", { projectId, photoId });
export const deleteProjectPhoto = (projectId: string, photoId: string) =>
  invoke<Project>("delete_project_photo", { projectId, photoId });
export const setProjectPhotosLiked = (projectId: string, photoIds: string[], liked: boolean) =>
  invoke<{ project: Project; failures: string[] }>("set_project_photos_liked", {
    projectId,
    photoIds,
    liked,
  });

export interface WaitRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}
export interface ActionWait {
  retryCount?: number;
  retryIntervalMs?: number;
  mode: "immediate" | "fixed" | "change" | "result";
  fixedMs: number;
  stabilityMs: number;
  timeoutMs: number;
  region?: WaitRegion;
}
export interface MeituMacroStep {
  wait?: ActionWait;
  x: number;
  y: number;
  delayMs: number;
  type?: "tap" | "swipe";
  x2?: number;
  y2?: number;
  durationMs?: number;
}
export interface ProjectReplayProgress {
  stage: string;
  startPercent: number;
  endPercent: number;
  remainingMs: number;
}
export const tapMeituPreview = (x: number, y: number, captureSessionId: string) =>
  loggedInvoke<number | null>("meitu_preview_tap", { x, y, captureSessionId });
export const startMeituLiveCapture = (id: string) =>
  invoke<void>("start_meitu_live_capture", { id });
export const generateProjectThumbnail = (projectId: string, photoId: string, sourcePath: string) =>
  invoke<ArrayBuffer>("generate_thumbnail", { projectId, photoId, sourcePath });

export const getMeituLiveFrame = (id: string) => invoke<ArrayBuffer>("meitu_live_frame", { id });
export const refreshMeituCaptureGeometry = (id: string) =>
  invoke<void>("refresh_meitu_capture_geometry", { id });
export const stopMeituLiveCapture = (id: string) => invoke<void>("stop_meitu_live_capture", { id });
export const sendMeituPreviewTouch = (
  id: string,
  action: "down" | "move" | "up" | "cancel",
  x: number,
  y: number
) => invoke<number | null>("meitu_preview_touch", { id, action, x, y });
export interface ReplayInputDispatch {
  id: number;
  type: "tap" | "swipe";
  x: number;
  y: number;
  x2: number | null;
  y2: number | null;
  durationMs: number;
  retryIndex: number;
}

export interface ReplayStepProgress {
  dispatch: ReplayInputDispatch | null;
  wait: ActionWait | null;
  inputAttempt: number | null;
  retryCount: number;
  retryMs: number;
  stableMs: number | null;
  index: number;
  completed: boolean;
  projectWorker: number | null;
  runId: string | null;
  inputMs: number | null;
  delayMs: number | null;
  frameWaitMs: number | null;
}

export const cancelMeituReplay = (options: { projectWorker?: number; runId?: string } = {}) =>
  loggedInvoke<void>("cancel_meitu_replay", {
    projectWorker: options.projectWorker,
    runId: options.runId,
  });

export const replayMeituMacro = (
  steps: MeituMacroStep[],
  width: number,
  height: number,
  options: {
    captureSessionId?: string;
    projectProgress?: ProjectReplayProgress;
    projectWorker?: number;
    runId?: string;
    prefetchResultStep?: number;
    prefetchNext?: PrefetchPhotoRequest;
    onStep?: (progress: ReplayStepProgress) => void;
  } = {}
) => {
  const stepProgress = new Channel<ReplayStepProgress>(options.onStep);
  return loggedInvoke<void>("replay_meitu_macro", {
    steps,
    width,
    height,
    captureSessionId: options.captureSessionId,
    projectProgress: options.projectProgress,
    projectWorker: options.projectWorker,
    runId: options.runId,
    prefetchResultStep: options.prefetchResultStep,
    prefetchNext: options.prefetchNext,
    stepProgress,
  });
};

export const getMacroReferencePhoto = () => loggedInvoke<string>("macro_reference_photo");
// Non-blocking monitoring frame for a benchmark worker. An empty ArrayBuffer
// means the cached frame is unchanged; errors mean the display is gone.
export const getBenchmarkPreviewFrame = (projectWorker: number, lastSequence: number) =>
  invoke<ArrayBuffer>("benchmark_preview_frame", { projectWorker, lastSequence });
export const storeBenchmarkExport = (
  source: string,
  runId: string,
  worker: number,
  jobId: number
) => loggedInvoke<string>("store_benchmark_export", { source, runId, worker, jobId });

export interface BenchmarkTelemetry {
  elapsedSeconds: number;
  samples: number;
  totalCpuPercent: number;
  wsaCpuPercent: number;
  apricotCpuPercent: number;
  wsaMemoryMb: number;
  totalCpuAvg: number;
  totalCpuPeak: number;
  wsaCpuAvg: number;
  wsaCpuPeak: number;
  apricotCpuAvg: number;
  apricotCpuPeak: number;
  wsaMemoryAvgMb: number;
  wsaMemoryPeakMb: number;
  // Memory of the WSA VM process (vmmemWSA) alone; null when attribution
  // was unavailable for the whole run.
  wsaVmMemoryAvgMb: number | null;
  wsaVmMemoryPeakMb: number | null;
  wsaVmDetected: boolean;
  // Device-side conversion counters, sampled once at stop; null when no
  // project display was active for the run.
  displayAcquiredFrames: number | null;
  displayConvertedFrames: number | null;
  displayConversionSeconds: number | null;
  workers: number;
  monitoring: boolean;
  completedExports: number;
  photosPerMinute: number;
}

// Lightweight benchmark performance telemetry: one shared backend sampler per
// run, 1-second cadence. Sampling starts before batch preparation and stops
// after final cleanup.
export const startBenchmarkTelemetry = (workers: number, monitoring: boolean) =>
  loggedInvoke<void>("benchmark_telemetry_start", { workers, monitoring });
export const sampleBenchmarkTelemetry = () =>
  loggedInvoke<BenchmarkTelemetry>("benchmark_telemetry_sample");
export const stopBenchmarkTelemetry = (completedExports: number) =>
  loggedInvoke<BenchmarkTelemetry>("benchmark_telemetry_stop", { completedExports });
export const checkBridgeStatus = () => loggedInvoke<BridgeStatus>("check_bridge_status");
