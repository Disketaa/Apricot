import {
  MACRO_ICONS,
  type MacroAppearance,
  resolveMacroAppearance,
} from "@features/macro-appearance/macroAppearance";
import { MacroAppearanceDialog } from "@features/macro-appearance/MacroAppearanceDialog";
import {
  type ActionWait,
  cancelMeituReplay,
  getMacroReferencePhoto,
  onMeituProgress,
  openPhotoInMeitu,
  replayMeituMacro,
  type ReplayStepProgress,
  stopMeitu,
  tapMeituPreview,
} from "@shared/lib/tauri";
import { DESIGN_TOKENS } from "@shared/tokens/designTokens";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import {
  StudioButton,
  StudioConfirmDialog,
  StudioGalleryItem,
  StudioGalleryPage,
  StudioIconButton,
  StudioImageSurface,
  StudioLoadingGradient,
  StudioScreenTransition,
  StudioSlider,
  StudioSortableRow,
  StudioTextInput,
  StudioTimedProgress,
} from "@shared/ui";
import { ArrowLeft, Check, Clock, Palette, Pencil, X } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { beginMeituTouch } from "./liveTouch";
import { MacroHistoryPreview } from "./MacroHistoryPreview";
import {
  createSwipeAction,
  createTapAction,
  defaultWait,
  emptyMacro,
  enabledSteps,
  limitWait,
  loadMacros,
  type Macro,
  type NamedMacro,
  nextWait,
  saveMacros,
} from "./macroModel";
import {
  listMacroFrames,
  type MacroFrameMetadata,
  queueDeleteMacroFrames,
  queueMacroFrame,
  waitForMacroFrameQueue,
} from "./macroTimeline";
import { MacroTimeline } from "./MacroTimelineView";
import { emptyPreview, updatePreview } from "./playbackPreview";
import { useMeituLiveCapture } from "./useMeituLiveCapture";
import {
  Area,
  RetryControls,
  seconds,
  WaitInfo,
  WaitKnob,
  waitLabel,
  WaitTransition,
} from "./WaitEditor";

// Fixed Meitu editor geometry required before a click can be recorded.
const MEITU_EDITOR_WIDTH = 374;
const MEITU_EDITOR_HEIGHT = 805;
// Default delay for newly recorded steps; each step keeps its own delay control.
const DEFAULT_STEP_DELAY_MS = 1000;
const RECORDED_SWIPE_DURATION_MS = 100;

const actionCountLabel = (count: number) => {
  const mod10 = count % 10;
  const mod100 = count % 100;
  if (mod10 === 1 && mod100 !== 11) return `${count} действие`;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return `${count} действия`;
  return `${count} действий`;
};

// Waits for the blur removal transition on the live preview to finish, so the
// first macro action never runs while the loader is still visually active.
// Falls back after a bounded delay; skipped for prefers-reduced-motion.
const waitPreviewSettled = (surface: HTMLCanvasElement | null) =>
  new Promise<void>((resolve) => {
    if (
      !surface ||
      !surface.classList.contains("blur-sm") ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      resolve();
      return;
    }
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      window.clearTimeout(fallback);
      surface.removeEventListener("transitionend", onEnd);
      resolve();
    };
    const onEnd = (event: TransitionEvent) => {
      if (event.target === surface && event.propertyName === "filter") finish();
    };
    const fallback = window.setTimeout(finish, 450);
    surface.addEventListener("transitionend", onEnd);
  });

const MacroClockIcon = () => (
  <Clock size={12} strokeWidth={1.5} className="shrink-0 text-white/30" />
);

const macroMeta = (macro: Macro) => {
  const latest = Math.max(-1, ...macro.steps.map((step) => step.recordedAt ?? -1));
  return (
    <>
      <span className="truncate">{actionCountLabel(macro.steps.length)}</span>
      {latest >= 0 && (
        <>
          <span>·</span>
          <MacroClockIcon />
          <span>{new Date(latest).toLocaleDateString("ru-RU")}</span>
        </>
      )}
    </>
  );
};

export const MeituMacroPanel: React.FC = () => {
  const processing = useEditorStore((s) => s.isProcessing);
  const setProcessing = useEditorStore((s) => s.setProcessing);
  const [macros, setMacros] = useState<NamedMacro[]>(loadMacros);
  const [view, setView] = useState<"list" | "detail">("list");
  const [selectedId, setSelectedId] = useState<string | null>(() => null);
  const [name, setName] = useState("");
  const [appearanceDraft, setAppearanceDraft] = useState<MacroAppearance | null>(null);
  const selected = macros.find((item) => item.id === selectedId);
  const editorAppearance = appearanceDraft ?? resolveMacroAppearance(selected?.appearance);
  const ScenarioIcon = MACRO_ICONS[editorAppearance.icon].icon;
  const saveAppearance = (appearance: MacroAppearance) => {
    setMacros((items) =>
      items.map((item) => (item.id === selectedId ? { ...item, appearance } : item))
    );
    setAppearanceDraft(null);
  };
  const macro = selected ?? emptyMacro();
  const [choosing, choose] = useState<string | null>(null);
  const [phase, setPhase] = useState<ReplayStepProgress | null>(null);
  const [preview, setPreview] = useState(emptyPreview);

  const setMacro = (update: (previous: Macro) => Macro) => {
    if (!selectedId) return;
    setMacros((items) =>
      items.map((item) => (item.id === selectedId ? { ...item, ...update(item) } : item))
    );
  };
  const changeWait = (id: string, wait: ActionWait) =>
    setMacro((m) => ({
      ...m,
      steps: m.steps.map((s) => (s.id === id ? { ...s, wait: limitWait(wait) } : s)),
    }));
  useEffect(() => {
    saveMacros(macros);
  }, [macros]);
  const cancelRenameScenario = () => {
    skipScenarioRenameBlur.current = true;
    setEditingScenarioName(false);
    setScenarioNameDraft("");
  };
  const commitRenameScenario = () => {
    const trimmed = scenarioNameDraft.trim().slice(0, 80);
    if (trimmed && selectedId) {
      setMacros((items) =>
        items.map((item) => (item.id === selectedId ? { ...item, name: trimmed } : item))
      );
    }
    cancelRenameScenario();
  };
  const startRenameScenario = (currentName: string) => {
    skipScenarioRenameBlur.current = false;
    setScenarioNameDraft(currentName);
    setEditingScenarioName(true);
  };
  const startRenameStep = (stepId: string, currentName: string) => {
    choose(null);
    skipStepRenameBlur.current = false;

    setEditingStepId(stepId);
    setEditingName(currentName);
  };
  const cancelRenameStep = () => {
    choose(null);
    skipStepRenameBlur.current = true;
    setEditingStepId(null);
    setEditingName("");
  };
  const commitRenameStep = () => {
    const trimmed = editingName.trim().slice(0, 80);
    if (trimmed && editingStepId) {
      setMacro((m) => ({
        ...m,
        steps: m.steps.map((item) =>
          item.id === editingStepId ? { ...item, name: trimmed } : item
        ),
      }));
    }
    cancelRenameStep();
  };
  const create = () => {
    const trimmed = name.trim();
    if (!trimmed || busy) return;
    const item: NamedMacro = { ...emptyMacro(), id: crypto.randomUUID(), name: trimmed };
    setMacros((items) => [...items, item]);
    setName("");
    setSelectedId(item.id);
    setView("detail");
    cancelRenameScenario();
  };
  const openScenario = (id: string) => {
    choose(null);
    setSelectedId(id);
    setView("detail");
    cancelRenameScenario();
  };
  const confirmDeleteMacro = () => {
    if (!deletingMacro) return;
    void queueDeleteMacroFrames(deletingMacro.id).catch((e: unknown) =>
      setTimelineWarning(`Не удалось удалить снимки сценария: ${String(e)}`)
    );
    setMacros((items) => items.filter((item) => item.id !== deletingMacro.id));
    if (selectedId === deletingMacro.id) {
      setSelectedId(null);
      setView("list");
      setName("");
    }
    setDeletingMacro(null);
  };
  const [busy, setBusy] = useState(false);
  const [replayStepId, setReplayStepId] = useState<string | null>(null);
  const [replaying, setReplaying] = useState(false);
  const [openingMode, setOpeningMode] = useState<"recording" | "preview" | null>(null);
  const cancelReplay = useRef(false);
  const [replayCompletedIds, setReplayCompletedIds] = useState<string[] | null>(null);
  const activeReplayRow = useRef<HTMLDivElement>(null);
  const [focusedStepId, setFocusedStepId] = useState<string | null>(null);
  const [timelineStepId, setTimelineStepId] = useState<string | null>(null);
  useEffect(() => {
    if (replayStepId)
      activeReplayRow.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    else if (timelineStepId)
      activeReplayRow.current?.scrollIntoView({ block: "nearest", behavior: "instant" });
  }, [replayStepId, timelineStepId]);
  useEffect(() => {
    setReplayCompletedIds(null);
    setFocusedStepId(null);
    setHoveredStepId(null);
  }, [selectedId]);
  const playbackState = (id: string) =>
    replayStepId === id
      ? "active"
      : replayCompletedIds?.includes(id)
        ? "done"
        : replayCompletedIds
          ? "pending"
          : undefined;
  const [error, setError] = useState("");
  const [timelineWarning, setTimelineWarning] = useState("");
  const [sessionMode, setSessionMode] = useState<"recording" | "preview" | null>(null);
  // Startup progress driven by Rust `meitu://progress` events; kept monotonic
  // within one launch. 100% is only shown after the editor-ready barrier.
  const [startupProgress, setStartupProgress] = useState<{
    percent: number;
    stage: string;
  } | null>(null);
  const startupPercentRef = useRef(0);
  useEffect(() => {
    if (openingMode === null) return;
    let active = true;
    const unlistenPromise = onMeituProgress((progress) => {
      if (!active || progress.percent < startupPercentRef.current) return;
      startupPercentRef.current = progress.percent;
      setStartupProgress({ percent: progress.percent, stage: progress.stage });
    });
    return () => {
      active = false;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [openingMode]);
  const liveCapture = useMeituLiveCapture(
    sessionMode !== null || openingMode !== null,
    sessionMode !== null,
    setError
  );
  const started = sessionMode !== null;
  const [initialFrame, setInitialFrame] = useState<MacroFrameMetadata>();
  const [timelineFrames, setTimelineFrames] = useState<MacroFrameMetadata[]>([]);
  const activeWait = macro.steps.find((s) => s.id === replayStepId)?.wait;
  const status =
    phase && activeWait
      ? (phase.retryCount && phase.stableMs === null
          ? `Повтор ${phase.retryCount}/${activeWait.retryCount} · `
          : "") +
        (phase.stableMs === null
          ? activeWait.mode === "change"
            ? "Ожидание изменения…"
            : "Ожидание результата…"
          : "Стабилизация · " + seconds(phase.stableMs) + " / " + seconds(activeWait.stabilityMs)) +
        " · " +
        seconds(phase.frameWaitMs ?? 0)
      : undefined;
  const target =
    !replaying && !openingMode ? macro.steps.find((s) => s.id === choosing) : undefined;
  const previous = macro.steps[macro.steps.findIndex((s) => s.id === choosing) - 1];
  const beforeFrame =
    (target
      ? timelineFrames.reduce<MacroFrameMetadata | undefined>(
          (latest, frame) =>
            frame.kind === "recording" && frame.timelineMs <= (target.timelineMs ?? -1)
              ? frame
              : latest,
          undefined
        )
      : undefined) ??
    (previous ? timelineFrames.find((f) => f.actionId === previous.id) : initialFrame);
  const sourceFrame = beforeFrame ?? timelineFrames.find((f) => f.actionId === choosing);
  const overlay = target ? (
    <Area
      ratio={macro.width / macro.height}
      key={target.id}
      mode={target.wait?.mode}
      initial={target.wait?.region}
      post={!started && !beforeFrame}
      finish={(region) => {
        if (region) changeWait(target.id, { ...(target.wait ?? defaultWait()), region });
        else choose(null);
      }}
    />
  ) : null;
  const timelineEvents = useRef(new EventTarget());
  useEffect(() => {
    let active = true;
    if (started)
      return () => {
        active = false;
      };
    setInitialFrame(undefined);
    setTimelineFrames([]);
    if (selectedId) {
      void waitForMacroFrameQueue()
        .then(() => listMacroFrames(selectedId))
        .then((frames) => {
          if (active) {
            setInitialFrame(frames.find((f) => f.kind === "initial"));
            setTimelineFrames(frames.filter((frame) => frame.kind !== "initial"));
          }
        })
        .catch((e: unknown) => {
          if (active) setTimelineWarning(`Не удалось загрузить историю: ${String(e)}`);
        });
    }
    return () => {
      active = false;
    };
  }, [selectedId, started]);
  const [deletingMacro, setDeletingMacro] = useState<NamedMacro | null>(null);
  const [editingScenarioName, setEditingScenarioName] = useState(false);
  const [scenarioNameDraft, setScenarioNameDraft] = useState("");
  const skipScenarioRenameBlur = useRef(false);
  const skipStepRenameBlur = useRef(false);
  const [editingStepId, setEditingStepId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState("");
  const [hoveredStepId, setHoveredStepId] = useState<string | null>(null);
  const highlightedStep = replayStepId ?? hoveredStepId ?? timelineStepId ?? focusedStepId;
  const enabledIndices = macro.steps.flatMap((step, index) => (step.enabled ? [index] : []));
  const waitRegions =
    !target &&
    !replaying &&
    sessionMode !== "preview" &&
    !openingMode &&
    macro.steps.map((step) => {
      const wait = step.wait;
      if (!wait?.region || (wait.mode !== "change" && wait.mode !== "result")) return null;
      return (
        <div
          key={step.id}
          className="pointer-events-none absolute inset-0 motion-safe:transition-opacity"
          style={{ opacity: step.enabled && highlightedStep === step.id ? 1 : 0.35 }}
        >
          <Area
            ratio={macro.width / macro.height}
            mode={wait.mode}
            initial={wait.region}
            quiet={!step.enabled || highlightedStep !== step.id}
          />
        </div>
      );
    });
  const recordingRef = useRef(false);
  const actionGeneration = useRef(0);
  const pendingSnapshots = useRef(new Set<Promise<void>>());
  const sessionRef = useRef<{ scenarioId: string; startedAt: number; offset: number } | null>(null);
  const sampling = useRef(false);
  const { canvas, ready, sequence } = liveCapture;
  useEffect(() => {
    const session = sessionRef.current;
    if (sessionMode !== "recording" || !session || session.scenarioId !== selectedId) return;
    const pending = pendingSnapshots.current;
    sampling.current = true;
    let lastSequence = -1;
    let saving = false;
    const capture = () => {
      const surface = canvas.current;
      if (
        !sampling.current ||
        saving ||
        !ready.current ||
        !surface ||
        sessionRef.current !== session ||
        sequence.current === lastSequence ||
        surface.width !== MEITU_EDITOR_WIDTH ||
        surface.height !== MEITU_EDITOR_HEIGHT
      )
        return;
      lastSequence = sequence.current;
      saving = true;
      const task = queueMacroFrame(
        {
          id: crypto.randomUUID(),
          scenarioId: session.scenarioId,
          kind: "recording",
          capturedAt: Date.now(),
          timelineMs: session.offset + performance.now() - session.startedAt,
          width: surface.width,
          height: surface.height,
        },
        surface
      )
        .catch((captureError: unknown) => {
          if (sessionRef.current !== session) return;
          sampling.current = false;
          setTimelineWarning(String(captureError));
        })
        .finally(() => {
          saving = false;
          pending.delete(task);
        });
      pending.add(task);
    };
    capture();
    const timer = window.setInterval(capture, 200);
    return () => {
      sampling.current = false;
      window.clearInterval(timer);
    };
  }, [sessionMode, selectedId, canvas, ready, sequence]);
  const open = async (replay = false) => {
    console.log("[Apricot][scenario] открытие Meitu", { busy, started });
    if (busy || recordingRef.current || !selectedId) return false;
    const scenarioId = selectedId;
    choose(null);
    setOpeningMode(replay ? "preview" : "recording");
    if (!replay) setReplayCompletedIds(null);
    recordingRef.current = true;
    setBusy(true);
    setProcessing(true);
    setError("");
    startupPercentRef.current = 0;
    setStartupProgress({
      percent: 0,
      stage: replay ? "Запуск сценария…" : "Запуск Meitu…",
    });
    const openingStarted = performance.now();
    try {
      const captureId = await liveCapture.begin();
      const referencePath = await getMacroReferencePhoto();
      console.log("[Apricot][scenario] эталонное фото:", referencePath);
      await openPhotoInMeitu(
        referencePath,
        { face: 100, looks: 50, concealer: 100, texture: 100, filter: 50 },
        true,
        captureId
      );
      await liveCapture.waitForDimensions(MEITU_EDITOR_WIDTH, MEITU_EDITOR_HEIGHT);
      console.info("[Apricot][scenario] свежий кадр готов:", Date.now());
      startupPercentRef.current = 100;
      setStartupProgress({ percent: 100, stage: "Готово" });
      const p = { width: MEITU_EDITOR_WIDTH, height: MEITU_EDITOR_HEIGHT };
      const startedAt = performance.now();
      const existing = await listMacroFrames(scenarioId).catch((e: unknown) => {
        setTimelineWarning(`Не удалось загрузить историю: ${String(e)}`);
        return [];
      });
      const latest = Math.max(
        -1,
        ...existing.filter((frame) => frame.kind !== "initial").map((frame) => frame.timelineMs),
        ...macro.steps.map((step) => step.timelineMs ?? -1)
      );
      const offset = latest + 1;
      sessionRef.current = { scenarioId, startedAt, offset };
      console.log("[Apricot][scenario] превью получено:", p.width, p.height);
      setMacro((m) => ({
        ...m,
        width: m.steps.length ? m.width : p.width,
        height: m.steps.length ? m.height : p.height,
      }));
      setSessionMode(replay ? "preview" : "recording");
      // Keep the 100% overlay visible until the preview blur transition ends,
      // then remove the whole loading overlay.
      await waitPreviewSettled(liveCapture.canvas.current);
      console.info(
        "[Apricot][scenario] редактор готов, мс:",
        Math.round(performance.now() - openingStarted)
      );
      return true;
    } catch (e) {
      console.error("[Apricot][scenario] открытие Meitu не удалось:", e);
      setError(String(e));
      await stopMeitu().catch((closeError: unknown) =>
        setError((message) => `${message}\nНе удалось закрыть Meitu: ${String(closeError)}`)
      );
      setProcessing(false);
      return false;
    } finally {
      setOpeningMode(null);
      recordingRef.current = false;
      setBusy(false);
    }
  };
  const recordedPreviewSize = () => {
    const surface = liveCapture.canvas.current;
    if (!liveCapture.ready.current || !surface) {
      throw new Error("Превью Meitu недоступно. Дождитесь восстановления захвата.");
    }
    const p = { width: surface.width, height: surface.height };
    if (p.width !== MEITU_EDITOR_WIDTH || p.height !== MEITU_EDITOR_HEIGHT)
      throw new Error(
        `Ожидалась геометрия окна ${MEITU_EDITOR_WIDTH}×${MEITU_EDITOR_HEIGHT}, получено ${p.width}×${p.height}. Дождитесь калибровки Meitu.`
      );
    if (macro.steps.length && (macro.width !== p.width || macro.height !== p.height))
      throw new Error("Размер окна изменился. Очистите сценарий и запишите заново.");
    return p;
  };
  const sessionTime = (scenarioId: string) => {
    const session = sessionRef.current;
    if (!session || session.scenarioId !== scenarioId) {
      throw new Error("Откройте эталонное фото для этого сценария.");
    }
    return {
      recordedAt: Date.now(),
      timelineMs: session.offset + performance.now() - session.startedAt,
    };
  };
  const saveFrame = (
    scenarioId: string,
    kind: "afterAction" | "manual",
    p: { bytes: Uint8Array<ArrayBuffer>; width: number; height: number },
    actionId: string,
    timing: { recordedAt: number; timelineMs: number }
  ) => {
    const { recordedAt, timelineMs } = timing;
    void queueMacroFrame(
      {
        id: crypto.randomUUID(),
        scenarioId,
        actionId,
        kind,
        capturedAt: recordedAt,
        timelineMs,
        width: p.width,
        height: p.height,
      },
      new Uint8Array(p.bytes)
    ).catch((e: unknown) => setTimelineWarning(`Не удалось сохранить снимок: ${String(e)}`));
  };
  const saveActionFrame = (
    scenarioId: string,
    actionId: string,
    before: number | null,
    generation: number,
    timing: { recordedAt: number; timelineMs: number }
  ) => {
    if (before === null) return;
    const captureId = liveCapture.sessionId.current;
    const pending = liveCapture
      .snapshot(before)
      .then((frame) => {
        if (
          frame &&
          generation === actionGeneration.current &&
          captureId === liveCapture.sessionId.current &&
          sessionRef.current?.scenarioId === scenarioId
        ) {
          saveFrame(scenarioId, "afterAction", frame, actionId, timing);
        }
      })
      .catch((e: unknown) =>
        setTimelineWarning(`Не удалось получить снимок после действия: ${String(e)}`)
      )
      .finally(() => {
        pendingSnapshots.current.delete(pending);
      });
    pendingSnapshots.current.add(pending);
  };
  const startRecordingAction = (x: number, y: number) => {
    if (sessionMode !== "recording" || busy || recordingRef.current || !selectedId) return;
    const scenarioId = selectedId;
    try {
      const timing = sessionTime(scenarioId);
      const size = recordedPreviewSize();
      const captureId = liveCapture.sessionId.current;
      const generation = ++actionGeneration.current;
      setReplayCompletedIds(null);
      setError("");
      recordingRef.current = true;
      const finish = async (
        send: () => Promise<number | null>,
        swipe?: { x: number; y: number }
      ) => {
        setBusy(true);
        try {
          const before = await send();
          if (
            generation !== actionGeneration.current ||
            captureId !== liveCapture.sessionId.current ||
            sessionRef.current?.scenarioId !== scenarioId
          )
            return;
          const index = macro.steps.length + 1;
          const delay = macro.steps.length ? DEFAULT_STEP_DELAY_MS : 0;
          const action = {
            ...(swipe
              ? createSwipeAction(index, x, y, swipe.x, swipe.y, RECORDED_SWIPE_DURATION_MS, delay)
              : createTapAction(index, x, y, delay)),
            ...timing,
          };
          setMacro((m) => ({
            ...size,
            initialDelayMs: m.initialDelayMs ?? 0,
            steps: [
              ...m.steps.map((s, i) =>
                i === m.steps.length - 1 && !s.wait ? { ...s, wait: defaultWait(delay) } : s
              ),
              { ...action, delayMs: 0 },
            ],
          }));
          setHoveredStepId(null);
          setTimelineStepId(null);
          setFocusedStepId(action.id);
          saveActionFrame(scenarioId, action.id, before, generation, action);
        } catch (e) {
          setError(String(e));
        } finally {
          recordingRef.current = false;
          setBusy(false);
        }
      };
      return { captureId, finish };
    } catch (e) {
      setError(String(e));
    }
  };

  const beginGesture = (x: number, y: number) => {
    const action = startRecordingAction(x, y);
    if (!action) return;
    const touch = beginMeituTouch(action.captureId, [x, y]);
    return {
      move: touch.move,
      end: (x2: number, y2: number, swipe: boolean) => {
        void action.finish(() => touch.end(x2, y2), swipe ? { x: x2, y: y2 } : undefined);
      },
      cancel: () => {
        void touch
          .cancel()
          .catch(() => undefined)
          .finally(() => {
            recordingRef.current = false;
          });
      },
    };
  };

  const click = (x: number, y: number) => {
    const action = startRecordingAction(x, y);
    if (action) void action.finish(() => tapMeituPreview(x, y, action.captureId));
  };
  const run = async () => {
    const steps = enabledSteps(macro);
    if (
      !steps.length ||
      busy ||
      recordingRef.current ||
      sessionMode === "recording" ||
      (processing && !started)
    )
      return;
    if (steps.length > 200) {
      setError("Сценарий должен содержать не более 200 действий");
      return;
    }
    setReplaying(true);
    if (!started && !(await open(true))) {
      setReplaying(false);
      return;
    }
    const actionIds = macro.steps.filter((step) => step.enabled).map((step) => step.id);
    setReplayCompletedIds([]);
    setPreview(emptyPreview);
    setHoveredStepId(null);
    setTimelineStepId(null);
    setFocusedStepId(null);
    cancelReplay.current = false;
    recordingRef.current = true;
    setBusy(true);
    setError("");
    let listening = true;
    try {
      console.log("[Apricot][scenario] запуск сценария:", steps.length, "шагов");
      await waitPreviewSettled(liveCapture.canvas.current);
      if (cancelReplay.current) return;
      if (!liveCapture.ready.current || !liveCapture.sessionId.current) {
        throw new Error("Захват Meitu недоступен. Воспроизведение остановлено.");
      }
      await replayMeituMacro(steps, macro.width, macro.height, {
        captureSessionId: liveCapture.sessionId.current,
        onStep: (progress) => {
          if (!listening) return;
          const { index, completed } = progress;
          if (cancelReplay.current) {
            if (index === 0 && !completed) void cancelMeituReplay().catch(() => undefined);
            return;
          }
          const id = actionIds[index];
          if (!id) return;
          setPreview((current) => updatePreview(current, progress));
          if (progress.inputAttempt !== null) return;
          setPhase(!completed && progress.frameWaitMs !== null ? progress : null);
          if (completed) setReplayCompletedIds((ids) => [...(ids ?? []), id]);
          else setReplayStepId(id);
        },
      });
    } catch (e) {
      setPreview(emptyPreview);
      console.error("[Apricot][scenario] сценарий не выполнился:", e);
      setError(String(e));
    } finally {
      listening = false;
      setPhase(null);
      setReplayStepId(null);
      try {
        await stopMeitu();
        setSessionMode(null);
        setProcessing(false);
      } catch (e) {
        setError((message) =>
          [message, `Не удалось закрыть Meitu: ${String(e)}`].filter(Boolean).join("\n")
        );
      }
      setReplayCompletedIds(null);
      setPreview(emptyPreview);
      setReplaying(false);
      recordingRef.current = false;
      setBusy(false);
    }
  };
  const close = async () => {
    if (busy || recordingRef.current) return;
    recordingRef.current = true;
    setBusy(true);
    try {
      sampling.current = false;
      await Promise.allSettled(pendingSnapshots.current);
      await stopMeitu();
      setSessionMode(null);
      setReplayCompletedIds(null);
      setProcessing(false);
    } catch (e) {
      sampling.current = true;
      console.error("[Apricot][scenario] закрытие Meitu не удалось:", e);
      setError(String(e));
    } finally {
      recordingRef.current = false;
      setBusy(false);
    }
  };
  return (
    <div
      style={view === "detail" ? studioAccentStyle(editorAppearance.color) : undefined}
      className={
        view === "detail"
          ? "meitu-scenario-editor flex h-full min-h-0 min-w-0 flex-col gap-3 overflow-hidden"
          : "flex min-w-0 flex-col gap-3"
      }
    >
      {appearanceDraft && selected && (
        <MacroAppearanceDialog
          key={selected.id}
          name={selected.name}
          appearance={appearanceDraft}
          onChange={setAppearanceDraft}
          onCancel={() => setAppearanceDraft(null)}
          onSave={saveAppearance}
        />
      )}
      {timelineWarning && (
        <p role="alert" className="shrink-0 break-words text-xs text-amber-400">
          {timelineWarning}
        </p>
      )}
      {error && (
        <p role="alert" className="shrink-0 break-words text-xs text-red-400">
          {error}
        </p>
      )}
      <StudioScreenTransition
        screenKey={view}
        className={view === "detail" ? "flex min-h-0 min-w-0 flex-1 flex-col gap-3" : ""}
      >
        {view === "list" ? (
          <StudioGalleryPage
            eyebrow="APRICOT / СЦЕНАРИИ"
            title="Сценарии"
            subtitle="Настройка действий Meitu на стандартном фото."
            createTitle="Новый сценарий"
            createHint="Запишите последовательность действий Meitu на эталонном фото."
            placeholder="Название нового сценария"
            name={name}
            onNameChange={setName}
            onCreate={() => void create()}
            creating={busy}
            sectionTitle="Сценарии"
            count={macros.length}
            emptyText="Здесь появятся ваши сценарии"
            empty={macros.length === 0}
          >
            {macros.map((item) => {
              const appearance = resolveMacroAppearance(item.appearance);
              return (
                <StudioGalleryItem
                  key={item.id}
                  label={item.name}
                  meta={macroMeta(item)}
                  icon={MACRO_ICONS[appearance.icon].icon}
                  accent={appearance.color}
                  disabled={busy}
                  onDelete={() => setDeletingMacro(item)}
                  onOpen={() => openScenario(item.id)}
                />
              );
            })}
          </StudioGalleryPage>
        ) : (
          <>
            <div className="flex shrink-0 items-start gap-2">
              <div className="w-36 shrink-0 self-stretch">
                <StudioButton
                  icon={ArrowLeft}
                  label="К сценариям"
                  variant="secondary"
                  accent={editorAppearance.color}
                  fullHeight
                  disabled={started || busy}
                  onClick={() => setView("list")}
                />
              </div>
              <span className="meitu-scenario-icon flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <ScenarioIcon aria-hidden size={16} strokeWidth={1.5} />
              </span>
              <div className="min-w-0 flex-1">
                {editingScenarioName && selected ? (
                  <div
                    className="flex items-center justify-between gap-2"
                    onMouseDown={(event) => {
                      if ((event.target as HTMLElement).closest("[data-keep-focus]")) {
                        event.preventDefault();
                      }
                    }}
                  >
                    <div className="flex min-w-0 flex-1 items-center gap-3">
                      <div className="min-w-0 flex-1">
                        <StudioTextInput
                          plain
                          value={scenarioNameDraft}
                          onChange={(value) => setScenarioNameDraft(value.slice(0, 80))}
                          onEnter={commitRenameScenario}
                          onEscape={cancelRenameScenario}
                          onBlur={() => {
                            if (skipScenarioRenameBlur.current) {
                              skipScenarioRenameBlur.current = false;
                              return;
                            }
                            commitRenameScenario();
                          }}
                          placeholder="Название сценария"
                        />
                      </div>
                      <span className="shrink-0 text-xs leading-5 text-white/50 tabular-nums">
                        {macro.steps.length} действий · {macro.width} × {macro.height}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <div data-keep-focus className="w-32 shrink-0">
                        <StudioButton
                          icon={Check}
                          label="Сохранить"
                          disabled={busy || !scenarioNameDraft.trim()}
                          onClick={commitRenameScenario}
                        />
                      </div>
                      <div data-keep-focus className="w-8 shrink-0">
                        <StudioIconButton
                          icon={X}
                          label="Отменить переименование"
                          disabled={busy}
                          onClick={cancelRenameScenario}
                        />
                      </div>
                    </div>
                  </div>
                ) : (
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-3">
                      <h2
                        className="min-w-0 cursor-text truncate text-sm font-medium"
                        onDoubleClick={() => {
                          if (selected) startRenameScenario(selected.name);
                        }}
                      >
                        {selected?.name ?? "Новый сценарий"}
                      </h2>
                      <span className="shrink-0 text-xs leading-5 text-white/50 tabular-nums">
                        {macro.steps.length} действий · {macro.width} × {macro.height}
                      </span>
                    </div>
                    {selected && (
                      <div className="flex shrink-0 items-center gap-2">
                        <div className="shrink-0">
                          <StudioButton
                            icon={Palette}
                            label="Оформление"
                            variant="secondary"
                            accent={editorAppearance.color}
                            disabled={started || busy}
                            onClick={() =>
                              setAppearanceDraft(resolveMacroAppearance(selected.appearance))
                            }
                          />
                        </div>
                        <div className="w-40 shrink-0">
                          <StudioButton
                            icon={Pencil}
                            label="Переименовать"
                            variant="secondary"
                            accent={editorAppearance.color}
                            disabled={busy}
                            onClick={() => startRenameScenario(selected.name)}
                          />
                        </div>
                        <StudioIconButton
                          icon={X}
                          label={`Удалить сценарий ${selected.name}`}
                          accent={editorAppearance.color}
                          disabled={busy}
                          onClick={() => setDeletingMacro(selected)}
                        />
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>
            <div className="meitu-workspace min-h-0 min-w-0 flex-1">
              <div className="meitu-macro-grid meitu-macro-grid--detail min-h-0 min-w-0">
                <section className="meitu-scenario-panel flex min-h-0 min-w-0 flex-col gap-3 overflow-hidden rounded-xl border p-3">
                  <div className="macro-scroll min-h-0 flex-1 overflow-y-auto pr-3">
                    <div className="flex w-full flex-col gap-3">
                      {!!macro.initialDelayMs && (
                        <StudioSlider
                          disabled={busy || replaying}
                          label="Перед первым действием"
                          value={macro.initialDelayMs ?? 0}
                          min={0}
                          max={30000}
                          step={250}
                          onChange={(initialDelayMs) => setMacro((m) => ({ ...m, initialDelayMs }))}
                        />
                      )}
                      {macro.steps.map((step) => (
                        <div
                          key={step.id}
                          ref={
                            (replayStepId ?? timelineStepId) === step.id
                              ? activeReplayRow
                              : undefined
                          }
                          data-playback-state={playbackState(step.id)}
                          data-timeline-current={
                            (timelineStepId === step.id && !hoveredStepId) || undefined
                          }
                          className={`macro-step-row cursor-pointer relative flex min-w-0 items-center gap-3 overflow-hidden rounded-lg bg-white/[0.03] p-3 ${
                            step.enabled ? "" : "opacity-60"
                          }`}
                          onMouseEnter={() => {
                            // Sticky hover: moving the cursor over the gap
                            // between rows keeps the last action highlighted
                            // on the preview, timeline, and history frame.
                            if (!started) setFocusedStepId(step.id);
                            setHoveredStepId(step.id);
                          }}
                          onClick={(event) => {
                            if (
                              busy ||
                              editingStepId ||
                              (event.target as Element).closest(
                                'button, input, [popover], [role="slider"]'
                              )
                            )
                              return;
                            setFocusedStepId(step.id);
                            choose(
                              step.wait?.mode === "change" || step.wait?.mode === "result"
                                ? step.id
                                : null
                            );
                          }}
                        >
                          <div className="flex flex-col items-center tabular-nums">
                            <WaitKnob
                              wait={step.wait ?? defaultWait()}
                              change={(w) => {
                                if (!busy && !replaying) changeWait(step.id, w);
                              }}
                            />
                          </div>
                          <div className="flex min-w-0 flex-1 flex-col gap-0">
                            {editingStepId === step.id ? (
                              <div
                                className="flex min-w-0 flex-wrap items-center gap-2"
                                onMouseDown={(event) => {
                                  if ((event.target as HTMLElement).closest("button")) {
                                    event.preventDefault();
                                  }
                                }}
                              >
                                <div className="min-w-32 flex-1">
                                  <StudioTextInput
                                    plain
                                    compact
                                    value={editingName}
                                    onChange={(value) => setEditingName(value.slice(0, 80))}
                                    onEnter={commitRenameStep}
                                    onEscape={cancelRenameStep}
                                    onBlur={() => {
                                      if (skipStepRenameBlur.current) {
                                        skipStepRenameBlur.current = false;
                                        return;
                                      }
                                      commitRenameStep();
                                    }}

                                    placeholder="Название действия"
                                  />
                                </div>
                                <div className="w-32 shrink-0">
                                  <StudioButton
                                    icon={Check}
                                    label="Сохранить"
                                    disabled={busy || !editingName.trim()}
                                    onClick={commitRenameStep}
                                  />
                                </div>
                                <div className="w-8 shrink-0">
                                  <StudioIconButton
                                    icon={X}
                                    label="Отменить переименование"
                                    disabled={busy}
                                    onClick={cancelRenameStep}
                                  />
                                </div>
                              </div>
                            ) : (
                              <StudioSortableRow
                                label={
                                  <>
                                    <span className="block truncate">{step.name}</span>
                                    <span className="block truncate text-xs text-white/45 tabular-nums">
                                      {step.id === replayStepId && status ? (
                                        <span className="wait-enter inline-block">{status}</span>
                                      ) : step.type === "swipe" ? (
                                        `Свайп · X ${Math.round(step.x * macro.width)} Y ${Math.round(
                                          step.y * macro.height
                                        )} → X ${Math.round(step.x2 * macro.width)} Y ${Math.round(
                                          step.y2 * macro.height
                                        )} · ${step.durationMs} мс`
                                      ) : (
                                        `Клик · X ${Math.round(step.x * macro.width)} · Y ${Math.round(
                                          step.y * macro.height
                                        )}`
                                      )}
                                    </span>
                                  </>
                                }
                                selected={false}
                                disabled={busy}
                                flush
                                onSelect={() => {
                                  setFocusedStepId(step.id);
                                  choose(
                                    step.wait?.mode === "change" || step.wait?.mode === "result"
                                      ? step.id
                                      : null
                                  );
                                }}
                                trailing={
                                  <>
                                    <div
                                      className="mr-1 flex shrink-0 flex-col items-center rounded-md [&_button]:w-full [&_button]:justify-center [&_button:not(:hover)]:bg-transparent"
                                      style={{ backgroundColor: DESIGN_TOKENS.colors.divider }}
                                    >
                                      <div key={step.wait?.mode} className="wait-enter w-full">
                                        <StudioButton
                                          label={waitLabel(step.wait)}
                                          description="Переключить ожидание после действия"
                                          variant="text"
                                          disabled={busy || replaying}
                                          onClick={() => {
                                            const wait = nextWait(
                                              step.wait ?? defaultWait(),
                                              macro.width / macro.height
                                            );
                                            changeWait(step.id, wait);
                                            setFocusedStepId(step.id);
                                            choose(
                                              wait.mode === "change" || wait.mode === "result"
                                                ? step.id
                                                : null
                                            );
                                          }}
                                        />
                                      </div>
                                      <RetryControls
                                        wait={step.wait ?? defaultWait()}
                                        disabled={busy || replaying}
                                        change={(w) => changeWait(step.id, w)}
                                      />
                                    </div>
                                    <WaitInfo wait={step.wait ?? defaultWait()} />
                                    <StudioIconButton
                                      icon={Pencil}
                                      variant="ghost"
                                      label={`Переименовать ${step.name}`}
                                      disabled={busy}
                                      onClick={() => startRenameStep(step.id, step.name)}
                                    />
                                    <StudioIconButton
                                      icon={X}
                                      variant="ghost"
                                      label={`Удалить клик ${step.name}`}
                                      disabled={busy}
                                      onClick={() => {
                                        setHoveredStepId(null);
                                        if (selectedId) {
                                          void queueDeleteMacroFrames(selectedId, step.id).catch(
                                            (e: unknown) =>
                                              setTimelineWarning(
                                                `Не удалось удалить снимки действия: ${String(e)}`
                                              )
                                          );
                                        }
                                        setMacro((m) => ({
                                          ...m,
                                          steps: m.steps.filter((item) => item.id !== step.id),
                                        }));
                                      }}
                                    />
                                  </>
                                }
                              />
                            )}
                          </div>
                          {replayStepId === step.id &&
                            (step.wait?.mode === "fixed" || step.type === "swipe") && (
                              <StudioTimedProgress
                                durationMs={
                                  (step.wait?.mode === "fixed" ? step.wait.fixedMs : 0) +
                                  (step.type === "swipe" ? Math.min(step.durationMs, 500) : 0)
                                }
                              />
                            )}
                        </div>
                      ))}
                      {!macro.steps.length && (
                        <div className="rounded-xl border border-dashed border-white/10 p-8 text-center text-xs text-white/40">
                          Записанные клики появятся здесь
                        </div>
                      )}
                    </div>
                  </div>
                  <MacroTimeline
                    onCurrentAction={(id) => {
                      choose(null);
                      setHoveredStepId(null);
                      setTimelineStepId(id);
                      setFocusedStepId(null);
                    }}
                    scenarioId={selectedId}
                    initialDelayMs={macro.initialDelayMs}
                    waitStatus={status}
                    actions={macro.steps}
                    frames={timelineFrames}
                    disabled={started || busy}
                    imageWidth={macro.width}
                    imageHeight={macro.height}
                    focusActionId={replayStepId ?? focusedStepId}
                    playbackStepId={replayStepId}
                    highlightedActionId={highlightedStep}
                    completedStepIds={replayCompletedIds}
                    onFrame={(id, hover) =>
                      timelineEvents.current.dispatchEvent(
                        new CustomEvent("frame", { detail: { id, hover } })
                      )
                    }
                  />
                </section>
                <section className="meitu-scenario-panel flex min-h-0 min-w-0 flex-col gap-3 overflow-hidden rounded-xl border p-3">
                  <div className="macro-mode-buttons flex shrink-0 items-center">
                    <div
                      className={`macro-mode-buttons__item ${replaying || openingMode === "preview" ? "macro-mode-buttons__item--hidden" : ""}`}
                    >
                      <StudioButton
                        label={sessionMode === "recording" ? "Остановить запись" : "Запись"}
                        variant="destructive"
                        disabled={
                          busy || replaying || sessionMode === "preview" || (processing && !started)
                        }
                        onClick={() => void (sessionMode === "recording" ? close() : open())}
                      />
                    </div>
                    <div
                      className={`macro-mode-buttons__item ${sessionMode === "recording" || openingMode === "recording" ? "macro-mode-buttons__item--hidden" : ""}`}
                    >
                      <StudioButton
                        label={
                          replaying
                            ? "Остановить сценарий"
                            : sessionMode === "preview"
                              ? "Закрыть предпросмотр"
                              : "Запустить сценарий"
                        }
                        disabled={
                          (busy && (!replaying || openingMode !== null)) ||
                          sessionMode === "recording" ||
                          (processing && !started) ||
                          (sessionMode !== "preview" && !macro.steps.some((step) => step.enabled))
                        }
                        onClick={() => {
                          if (replaying) {
                            cancelReplay.current = true;
                            setPreview(emptyPreview);
                            setPhase(null);
                            void cancelMeituReplay().catch((cancelError: unknown) =>
                              setError(String(cancelError))
                            );
                          } else if (sessionMode === "preview") void close();
                          else void run();
                        }}
                      />
                    </div>
                  </div>
                  <div className="flex min-h-0 flex-1 items-center justify-center">
                    {(started && sessionRef.current?.scenarioId === selectedId) || openingMode ? (
                      <div
                        className={`relative meitu-preview-box ${(openingMode ?? sessionMode) === "preview" ? "meitu-preview-box--playing" : openingMode ? "meitu-preview-box--loading" : "meitu-preview-box--recording"}`}
                      >
                        <StudioImageSurface
                          src=""
                          points={macro.steps.map((step) => ({
                            id: step.id,
                            x: step.x,
                            y: step.y,
                            ...(step.type === "swipe" ? { x2: step.x2, y2: step.y2 } : {}),
                            disabled: !step.enabled,
                            playbackState: playbackState(step.id),
                            delayMs: 0,
                            ...(step.type === "swipe" ? { durationMs: step.durationMs } : {}),
                          }))}
                          highlightedId={highlightedStep}
                          inputs={preview.inputs.map((input) => ({
                            ...input,
                            index: enabledIndices[input.index],
                          }))}
                          onInputEnd={(key) =>
                            setPreview((current) => ({
                              ...current,
                              inputs: current.inputs.filter((input) => input.key !== key),
                            }))
                          }
                          playing={sessionMode === "preview"}
                          preserveBrightnessWhenDisabled
                          liveCanvasRef={liveCapture.canvas}
                          disabled={
                            !!target ||
                            busy ||
                            sessionMode !== "recording" ||
                            !liveCapture.available
                          }
                          loading={openingMode !== null || !liveCapture.available}
                          onPoint={click}
                          beginGesture={beginGesture}
                        />
                        {waitRegions}
                        <WaitTransition>{overlay}</WaitTransition>
                        {preview.regions.map(({ index, retry, stableMs, completed }) => {
                          const step = macro.steps[enabledIndices[index]];
                          const wait = step?.wait;
                          if (!wait?.region) return null;
                          return (
                            <div
                              key={step.id}
                              className="pointer-events-none absolute inset-0 z-30"
                              data-wait-complete={completed || undefined}
                              onAnimationEnd={(event) => {
                                if (completed && event.target === event.currentTarget)
                                  setPreview((current) => ({
                                    ...current,
                                    regions: current.regions.filter(
                                      (region) => region.index !== index
                                    ),
                                  }));
                              }}
                            >
                              <Area
                                ratio={macro.width / macro.height}
                                mode={wait.mode}
                                initial={wait.region}
                                retry={retry}
                                confirmed={stableMs !== null || completed}
                                completed={completed}
                                progress={
                                  completed ? 1 : Math.min(1, (stableMs ?? 0) / wait.stabilityMs)
                                }
                              />
                            </div>
                          );
                        })}
                        {openingMode && startupProgress && (
                          <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center">
                            <div className="flex w-3/5 min-w-40 flex-col gap-2 rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/85 p-3 backdrop-blur-xl">
                              <div className="flex items-baseline justify-between gap-2 text-[12px]">
                                <span className="truncate text-white/90">
                                  {startupProgress.stage}
                                </span>
                                <span className="shrink-0 text-white/55 tabular-nums">
                                  {startupProgress.percent}%
                                </span>
                              </div>
                              <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
                                <div
                                  className="h-full rounded-full bg-[#FB9F3A] transition-all duration-300"
                                  style={{ width: `${startupProgress.percent}%` }}
                                />
                              </div>
                            </div>
                          </div>
                        )}
                      </div>
                    ) : (timelineFrames.length || initialFrame) && !openingMode ? (
                      <MacroHistoryPreview
                        forcedId={target ? sourceFrame?.id : undefined}
                        frames={timelineFrames}
                        events={timelineEvents.current}
                        points={macro.steps.map((step) => ({
                          id: step.id,
                          pressed:
                            step.type === "tap" && timelineStepId === step.id && !hoveredStepId,
                          x: step.x,
                          y: step.y,
                          ...(step.type === "swipe" ? { x2: step.x2, y2: step.y2 } : {}),
                          disabled: !step.enabled,
                        }))}
                        highlightedId={highlightedStep}
                      >
                        {waitRegions}
                        <WaitTransition>{overlay}</WaitTransition>
                      </MacroHistoryPreview>
                    ) : (
                      <div className="meitu-preview-box relative flex items-center justify-center rounded-lg bg-black/30 text-center text-xs text-white/40">
                        {busy && <StudioLoadingGradient />}
                        <span className={busy ? "text-center blur-sm" : "text-center"}>
                          {busy ? "Запуск Meitu…" : "Здесь появится Meitu"}
                        </span>
                      </div>
                    )}
                  </div>
                </section>
              </div>
            </div>
          </>
        )}
      </StudioScreenTransition>
      {deletingMacro && (
        <StudioConfirmDialog
          title="Удалить сценарий?"
          description={`Сценарий «${deletingMacro.name}» и все его действия будут удалены без возможности восстановления.`}
          busy={busy}
          onCancel={() => setDeletingMacro(null)}
          onConfirm={confirmDeleteMacro}
        />
      )}
    </div>
  );
};
