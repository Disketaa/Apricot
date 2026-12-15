import {
  getMacroReferencePhoto,
  getMeituPreview,
  openPhotoInMeitu,
  replayMeituMacro,
  stopMeitu,
  swipeMeituPreview,
  tapMeituPreview,
} from "@shared/lib/tauri";
import {
  StudioButton,
  StudioConfirmDialog,
  StudioIconButton,
  StudioImageSurface,
  StudioLoadingGradient,
  StudioSlider,
  StudioSortableRow,
  StudioTextInput,
} from "@shared/ui";
import {
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  Eye,
  EyeOff,
  MousePointerClick,
  Pencil,
  RotateCw,
  X,
} from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  createSwipeAction,
  createTapAction,
  emptyMacro,
  enabledSteps,
  loadMacros,
  type Macro,
  type MacroAction,
  type NamedMacro,
  saveMacros,
} from "./macroModel";

// Fixed Meitu editor geometry required before a click can be recorded.
const MEITU_EDITOR_WIDTH = 374;
const MEITU_EDITOR_HEIGHT = 805;

export const MeituMacroPanel: React.FC = () => {
  const processing = useEditorStore((s) => s.isProcessing);
  const setProcessing = useEditorStore((s) => s.setProcessing);
  const [macros, setMacros] = useState<NamedMacro[]>(loadMacros);
  const [selectedId, setSelectedId] = useState<string | null>(() => null);
  const [name, setName] = useState("");
  const [draft, setDraft] = useState<Macro>(emptyMacro);
  const selected = macros.find((item) => item.id === selectedId);
  const macro = selected ?? draft;
  const setMacro = (update: (previous: Macro) => Macro) => {
    if (selectedId)
      setMacros((items) =>
        items.map((item) => (item.id === selectedId ? { ...item, ...update(item) } : item))
      );
    else setDraft(update);
  };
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
  const startRenameStep = (stepId: string, currentName: string) => {
    setEditingStepId(stepId);
    setEditingName(currentName);
  };
  const cancelRenameStep = () => {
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
  const duplicateStep = (stepId: string) => {
    setMacro((m) => {
      const index = m.steps.findIndex((item) => item.id === stepId);
      if (index < 0) return m;
      const steps = [...m.steps];
      steps.splice(index + 1, 0, { ...steps[index], id: crypto.randomUUID() });
      return { ...m, steps };
    });
  };
  const toggleStep = (stepId: string) => {
    setMacro((m) => ({
      ...m,
      steps: m.steps.map((item) =>
        item.id === stepId ? { ...item, enabled: !item.enabled } : item
      ),
    }));
  };
  const moveStep = (from: number, to: number) => {
    if (from === to) return;
    setMacro((m) => {
      if (from < 0 || from >= m.steps.length || to < 0 || to >= m.steps.length) return m;
      const steps = [...m.steps];
      const [item] = steps.splice(from, 1);
      steps.splice(to, 0, item);
      return { ...m, steps };
    });
  };
  const create = () => {
    const trimmed = name.trim();
    if (!trimmed) return;
    const item = { ...draft, id: crypto.randomUUID(), name: trimmed };
    setMacros((items) => [...items, item]);
    setSelectedId(item.id);
    setDraft(emptyMacro());
    setName("");
  };
  const confirmDeleteMacro = () => {
    if (!deletingMacro) return;
    setMacros((items) => items.filter((item) => item.id !== deletingMacro.id));
    if (selectedId === deletingMacro.id) {
      setSelectedId(null);
      setDraft(emptyMacro());
      setName("");
      cancelRenameStep();
    }
    setDeletingMacro(null);
  };
  const rename = () => {
    const trimmed = name.trim();
    if (!trimmed || !selectedId) return;
    setMacros((items) =>
      items.map((item) => (item.id === selectedId ? { ...item, name: trimmed } : item))
    );
    setName("");
  };
  const move = (from: number, to: number) =>
    setMacros((items) => {
      if (from < 0 || from >= items.length || to < 0 || to >= items.length || from === to)
        return items;
      const next = [...items];
      const [item] = next.splice(from, 1);
      next.splice(to, 0, item);
      return next;
    });
  const [src, setSrc] = useState("");
  const [delay, setDelay] = useState(1000);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [started, setStarted] = useState(false);
  const [deletingMacro, setDeletingMacro] = useState<NamedMacro | null>(null);
  const [editingScenarioName, setEditingScenarioName] = useState(false);
  const [scenarioNameDraft, setScenarioNameDraft] = useState("");
  const skipScenarioRenameBlur = useRef(false);
  const [editingStepId, setEditingStepId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState("");
  const [hoveredStepId, setHoveredStepId] = useState<string | null>(null);
  const recordingRef = useRef(false);
  const url = useRef("");
  const lastBytes = useRef<Uint8Array<ArrayBuffer> | null>(null);
  useEffect(
    () => () => {
      if (url.current) URL.revokeObjectURL(url.current);
    },
    []
  );
  const refresh = async () => {
    const p = await getMeituPreview();
    const bytes = new Uint8Array(p.bytes);
    const same =
      lastBytes.current !== null &&
      lastBytes.current.length === bytes.length &&
      bytes.every((b, i) => b === lastBytes.current?.[i]);
    if (same) return p;
    lastBytes.current = bytes;
    const next = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
    if (url.current) URL.revokeObjectURL(url.current);
    url.current = next;
    setSrc(next);
    return p;
  };
  useEffect(() => {
    if (!started || busy) return;
    let pending = false;
    const timer = setInterval(() => {
      if (pending) return;
      pending = true;
      void refresh()
        .catch(() => {})
        .finally(() => {
          pending = false;
        });
    }, 2000);
    return () => clearInterval(timer);
  }, [started, busy]);
  const open = async () => {
    console.log("[Apricot][scenario] открытие Meitu", { busy, started });
    if (busy) return;
    setBusy(true);
    setProcessing(true);
    setError("");
    try {
      const referencePath = await getMacroReferencePhoto();
      console.log("[Apricot][scenario] эталонное фото:", referencePath);
      await openPhotoInMeitu(
        referencePath,
        { face: 100, looks: 50, concealer: 100, texture: 100, filter: 50 },
        true
      );
      const p = await refresh();
      console.log("[Apricot][scenario] превью получено:", p.width, p.height);
      setMacro((m) => ({
        ...m,
        width: m.steps.length ? m.width : p.width,
        height: m.steps.length ? m.height : p.height,
      }));
      setStarted(true);
    } catch (e) {
      console.error("[Apricot][scenario] открытие Meitu не удалось:", e);
      setError(String(e));
      setProcessing(false);
    } finally {
      setBusy(false);
    }
  };
  const recordedPreviewSize = async () => {
    const p = await getMeituPreview();
    if (p.width !== MEITU_EDITOR_WIDTH || p.height !== MEITU_EDITOR_HEIGHT)
      throw new Error(
        `Ожидалась геометрия окна ${MEITU_EDITOR_WIDTH}×${MEITU_EDITOR_HEIGHT}, получено ${p.width}×${p.height}. Дождитесь калибровки Meitu.`
      );
    if (macro.steps.length && (macro.width !== p.width || macro.height !== p.height))
      throw new Error("Размер окна изменился. Очистите макрос и запишите заново.");
    return p;
  };
  const click = async (x: number, y: number) => {
    // A synchronous ref guard: two clicks in the same tick must not both reach ADB.
    if (busy || recordingRef.current) return;
    recordingRef.current = true;
    setBusy(true);
    setError("");
    try {
      console.log("[Apricot][scenario] клик по превью:", x, y);
      const p = await recordedPreviewSize();
      await tapMeituPreview(x, y);
      setMacro((m) => ({
        width: p.width,
        height: p.height,
        steps: [...m.steps, createTapAction(m.steps.length + 1, x, y, delay)],
      }));
      await refresh();
    } catch (e) {
      console.error("[Apricot][scenario] клик не удался:", e);
      setError(String(e));
    } finally {
      recordingRef.current = false;
      setBusy(false);
    }
  };
  const swipe = async (x: number, y: number, x2: number, y2: number, durationMs: number) => {
    if (busy || recordingRef.current) return;
    recordingRef.current = true;
    setBusy(true);
    setError("");
    try {
      console.log("[Apricot][scenario] свайп по превью:", x, y, x2, y2, durationMs);
      const p = await recordedPreviewSize();
      await swipeMeituPreview(x, y, x2, y2, durationMs);
      setMacro((m) => ({
        width: p.width,
        height: p.height,
        steps: [...m.steps, createSwipeAction(m.steps.length + 1, x, y, x2, y2, durationMs, delay)],
      }));
      await refresh();
    } catch (e) {
      console.error("[Apricot][scenario] свайп не удался:", e);
      setError(String(e));
    } finally {
      recordingRef.current = false;
      setBusy(false);
    }
  };
  const run = async () => {
    const steps = enabledSteps(macro);
    if (!steps.length || busy || recordingRef.current) return;
    recordingRef.current = true;
    setBusy(true);
    setError("");
    try {
      console.log("[Apricot][scenario] запуск макроса:", steps.length, "шагов");
      await replayMeituMacro(steps, macro.width, macro.height);
      await refresh();
    } catch (e) {
      console.error("[Apricot][scenario] макрос не выполнился:", e);
      setError(String(e));
    } finally {
      recordingRef.current = false;
      setBusy(false);
    }
  };
  const repeatStep = async (step: MacroAction) => {
    if (busy || recordingRef.current) return;
    recordingRef.current = true;
    setBusy(true);
    setError("");
    setHoveredStepId(step.id);
    try {
      console.log("[Apricot][scenario] повтор действия:", step.name, step.type);
      // A single repeat executes immediately, without the step delay.
      const single = enabledSteps({
        width: macro.width,
        height: macro.height,
        steps: [{ ...step, enabled: true, delayMs: 0 }],
      });
      await replayMeituMacro(single, macro.width, macro.height);
      await refresh();
    } catch (e) {
      console.error("[Apricot][scenario] повтор действия не удался:", e);
      setError(String(e));
    } finally {
      recordingRef.current = false;
      setBusy(false);
      setHoveredStepId(null);
    }
  };
  const close = async () => {
    setBusy(true);
    try {
      await stopMeitu();
    } catch (e) {
      console.error("[Apricot][scenario] закрытие Meitu не удалось:", e);
      setError(String(e));
    } finally {
      setStarted(false);
      setProcessing(false);
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-1 flex-col gap-4 overflow-hidden p-4">
      {error && (
        <p role="alert" className="shrink-0 break-words text-xs text-red-400">
          {error}
        </p>
      )}
      <div className="meitu-workspace">
        <div className="meitu-macro-grid">
          <section className="macro-scroll flex min-h-0 min-w-0 flex-col gap-3 rounded-xl border border-white/[0.08] p-3">
            <h2 className="text-sm font-medium">Сценарии</h2>
            <StudioTextInput
              value={name}
              onChange={setName}
              placeholder={
                selected ? "Название нового сценария или новое имя" : "Название сценария"
              }
            />
            <StudioButton label="Создать" disabled={busy || !name.trim()} onClick={create} />
            {selected && (
              <StudioButton
                label="Переименовать"
                variant="secondary"
                disabled={busy || !name.trim()}
                onClick={rename}
              />
            )}
            <div className="flex flex-col gap-2">
              {macros.map((item, index) => (
                <div key={item.id} className="px-1">
                  <StudioSortableRow
                    index={index}
                    label={item.name}
                    selected={item.id === selectedId}
                    disabled={busy}
                    first={index === 0}
                    last={index === macros.length - 1}
                    onSelect={() => {
                      setSelectedId(item.id);
                      cancelRenameStep();
                      cancelRenameScenario();
                    }}
                    onMove={(target) => move(index, target)}
                    trailing={
                      <>
                        <span
                          className="mr-1 flex items-center gap-1 text-xs text-white/50 tabular-nums"
                          title="Действий"
                        >
                          <MousePointerClick
                            size={14}
                            strokeWidth={1.5}
                            className="text-white/40"
                          />
                          {item.steps.length}
                        </span>
                        <StudioIconButton
                          icon={X}
                          variant="ghost"
                          label={`Удалить сценарий ${item.name}`}
                          disabled={busy}
                          onClick={() => setDeletingMacro(item)}
                        />
                      </>
                    }
                  />
                </div>
              ))}
              {!macros.length && <p className="text-xs text-white/40">Сценариев пока нет</p>}
            </div>
          </section>
          <section className="macro-scroll flex min-h-0 min-w-0 flex-col gap-3 rounded-xl border border-white/[0.08] p-3">
            {editingScenarioName && selected ? (
              <div
                className="flex items-start justify-between gap-2"
                onMouseDown={(event) => {
                  if ((event.target as HTMLElement).closest("[data-keep-focus]")) {
                    event.preventDefault();
                  }
                }}
              >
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
                      cancelRenameScenario();
                    }}
                    placeholder="Название сценария"
                  />
                  <p className="mt-1 text-xs text-white/50 tabular-nums">
                    {macro.steps.length} действий · {macro.width} × {macro.height}
                  </p>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <span data-keep-focus className="contents">
                    <StudioIconButton
                      icon={Check}
                      variant="ghost"
                      label="Сохранить название"
                      disabled={busy || !scenarioNameDraft.trim()}
                      onClick={commitRenameScenario}
                    />
                  </span>
                  <StudioIconButton
                    icon={X}
                    variant="ghost"
                    label="Отменить переименование"
                    disabled={busy}
                    onClick={cancelRenameScenario}
                  />
                </div>
              </div>
            ) : (
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <h2
                    className="cursor-text truncate text-sm font-medium"
                    onDoubleClick={() => {
                      if (!selected) return;
                      setScenarioNameDraft(selected.name);
                      setEditingScenarioName(true);
                    }}
                  >
                    {selected?.name ?? "Новый сценарий"}
                  </h2>
                  <p className="mt-1 text-xs text-white/50 tabular-nums">
                    {macro.steps.length} действий · {macro.width} × {macro.height}
                  </p>
                </div>
                {selected && (
                  <div className="flex shrink-0 items-center gap-1">
                    <StudioIconButton
                      icon={Pencil}
                      label="Переименовать сценарий"
                      disabled={busy}
                      onClick={() => {
                        setScenarioNameDraft(selected.name);
                        setEditingScenarioName(true);
                      }}
                    />
                    <StudioIconButton
                      icon={X}
                      variant="ghost"
                      label={`Удалить сценарий ${selected.name}`}
                      disabled={busy}
                      onClick={() => setDeletingMacro(selected)}
                    />
                  </div>
                )}
              </div>
            )}
            <div className="w-full">
              <StudioSlider
                label="Задержка для нового клика"
                value={delay}
                min={0}
                max={10000}
                step={250}
                unit=" мс"
                onChange={setDelay}
              />
            </div>
            <div className="flex flex-wrap gap-2">
              <div className="min-w-0 flex-1">
                <StudioButton
                  label="Сохранить как новый сценарий"
                  variant="secondary"
                  disabled={busy || !macro.steps.length || !!selected || !name.trim()}
                  onClick={create}
                />
              </div>
              <div className="min-w-0 flex-1">
                <StudioButton
                  label="Очистить шаги"
                  variant="secondary"
                  disabled={busy || !macro.steps.length}
                  onClick={() => {
                    setMacro(() => emptyMacro());
                    cancelRenameStep();
                  }}
                />
              </div>
            </div>
            <div className="flex w-full flex-col gap-3">
              {macro.steps.map((step, index) => (
                <div
                  key={step.id}
                  className={`flex min-w-0 flex-col gap-2 px-1 py-1 ${step.enabled ? "" : "opacity-60"}`}
                  onMouseEnter={() => setHoveredStepId(step.id)}
                  onMouseLeave={() => setHoveredStepId(null)}
                >
                  {editingStepId === step.id ? (
                    <div className="flex min-w-0 flex-wrap items-center gap-2">
                      <div className="min-w-32 flex-1">
                        <StudioTextInput
                          value={editingName}
                          onChange={(value) => setEditingName(value.slice(0, 80))}
                          onEnter={commitRenameStep}
                          placeholder="Название действия"
                        />
                      </div>
                      <div className="w-24 shrink-0">
                        <StudioButton
                          label="Сохранить"
                          disabled={busy || !editingName.trim()}
                          onClick={commitRenameStep}
                        />
                      </div>
                      <div className="w-24 shrink-0">
                        <StudioButton
                          label="Отмена"
                          variant="secondary"
                          disabled={busy}
                          onClick={cancelRenameStep}
                        />
                      </div>
                    </div>
                  ) : (
                    <StudioSortableRow
                      index={index}
                      label={step.name}
                      selected={false}
                      disabled={busy}
                      first={index === 0}
                      last={index === macro.steps.length - 1}
                      onSelect={() => startRenameStep(step.id, step.name)}
                      trailing={
                        <>
                          <StudioIconButton
                            icon={ChevronUp}
                            variant="ghost"
                            label={`Переместить ${step.name} выше`}
                            disabled={busy || index === 0}
                            onClick={() => moveStep(index, index - 1)}
                          />
                          <StudioIconButton
                            icon={ChevronDown}
                            variant="ghost"
                            label={`Переместить ${step.name} ниже`}
                            disabled={busy || index === macro.steps.length - 1}
                            onClick={() => moveStep(index, index + 1)}
                          />
                          <StudioIconButton
                            icon={Copy}
                            variant="ghost"
                            label={`Дублировать ${step.name}`}
                            disabled={busy}
                            onClick={() => duplicateStep(step.id)}
                          />
                          <StudioIconButton
                            icon={step.enabled ? EyeOff : Eye}
                            variant="ghost"
                            label={
                              step.enabled ? `Отключить ${step.name}` : `Включить ${step.name}`
                            }
                            disabled={busy}
                            onClick={() => toggleStep(step.id)}
                          />
                          <StudioIconButton
                            icon={RotateCw}
                            variant="ghost"
                            label={`Повторить ${step.name}`}
                            disabled={busy || !started}
                            onClick={() => void repeatStep(step)}
                          />
                          <StudioIconButton
                            icon={X}
                            variant="ghost"
                            label={`Удалить клик ${step.name}`}
                            disabled={busy}
                            onClick={() => {
                              setHoveredStepId(null);
                              setMacro((m) => ({
                                ...m,
                                steps: m.steps.filter((item) => item.id !== step.id),
                              }));
                            }}
                          />
                        </>
                      }
                      onMove={(target) => moveStep(index, target)}
                    />
                  )}
                  <p className="px-1 text-xs text-white/45 tabular-nums">
                    {step.type === "swipe"
                      ? `Свайп · X ${Math.round(step.x * macro.width)} Y ${Math.round(step.y * macro.height)} → X ${Math.round(step.x2 * macro.width)} Y ${Math.round(step.y2 * macro.height)} · ${step.durationMs} мс`
                      : `Клик · X ${Math.round(step.x * macro.width)} · Y ${Math.round(step.y * macro.height)}`}
                  </p>
                  <StudioSlider
                    label="Задержка перед кликом"
                    value={step.delayMs}
                    min={0}
                    max={30000}
                    step={250}
                    unit=" мс"
                    onChange={(value) =>
                      setMacro((m) => ({
                        ...m,
                        steps: m.steps.map((item) =>
                          item.id === step.id ? { ...item, delayMs: value } : item
                        ),
                      }))
                    }
                  />
                </div>
              ))}
              {!macro.steps.length && (
                <div className="rounded-xl border border-dashed border-white/10 p-8 text-center text-xs text-white/40">
                  Записанные клики появятся здесь
                </div>
              )}
            </div>
          </section>
          <section className="flex min-h-0 min-w-0 flex-col gap-3 overflow-hidden rounded-xl border border-white/[0.08] p-3">
            <div className="flex shrink-0 items-center gap-2">
              <div className="min-w-0 flex-1">
                <StudioButton
                  label={started ? "Открыть фото заново" : "Открыть фото в Meitu"}
                  disabled={busy || (processing && !started)}
                  onClick={() => void open()}
                />
              </div>
              <div className="min-w-0 flex-1">
                <StudioButton
                  label="Запустить сценарий"
                  disabled={!started || busy || !macro.steps.some((step) => step.enabled)}
                  onClick={() => void run()}
                />
              </div>
              {started && (
                <div className="w-20 shrink-0">
                  <StudioButton
                    label="Закрыть"
                    variant="secondary"
                    disabled={busy}
                    onClick={() => void close()}
                  />
                </div>
              )}
            </div>
            <div className="flex min-h-0 flex-1 items-center justify-center">
              {src && started ? (
                <div className="meitu-preview-box">
                  <StudioImageSurface
                    src={src}
                    points={macro.steps.map((step) => ({
                      id: step.id,
                      x: step.x,
                      y: step.y,
                      ...(step.type === "swipe" ? { x2: step.x2, y2: step.y2 } : {}),
                      disabled: !step.enabled,
                    }))}
                    highlightedId={hoveredStepId}
                    disabled={busy}
                    loading={busy}
                    onPoint={(x, y) => void click(x, y)}
                    onSwipe={(x, y, x2, y2, durationMs) => void swipe(x, y, x2, y2, durationMs)}
                  />
                </div>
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
