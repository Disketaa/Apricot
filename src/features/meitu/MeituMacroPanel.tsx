import {
  type BridgeStatus,
  checkBridgeStatus,
  getMacroReferencePhoto,
  getMeituPreview,
  openPhotoInMeitu,
  replayMeituMacro,
  stopMeitu,
  tapMeituPreview,
} from "@shared/lib/tauri";
import {
  StudioButton,
  StudioImageSurface,
  StudioLoadingGradient,
  StudioSlider,
  StudioSortableRow,
  StudioTextInput,
} from "@shared/ui";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  createTapAction,
  emptyMacro,
  enabledSteps,
  loadMacros,
  type Macro,
  type NamedMacro,
  saveMacros,
} from "./macroModel";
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
  const create = () => {
    const trimmed = name.trim();
    if (!trimmed) return;
    const item = { ...draft, id: crypto.randomUUID(), name: trimmed };
    setMacros((items) => [...items, item]);
    setSelectedId(item.id);
    setDraft(emptyMacro());
    setName("");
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
  const [diagnostics, setDiagnostics] = useState<BridgeStatus | null>(null);
  const [editingStepId, setEditingStepId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState("");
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
  const diagnose = async () => {
    setBusy(true);
    try {
      const status = await checkBridgeStatus();
      setDiagnostics(status);
      console.log("[Apricot][scenario] диагностика моста:", status);
    } catch (e) {
      console.error("[Apricot][scenario] диагностика не удалась:", e);
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const click = async (x: number, y: number) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      console.log("[Apricot][scenario] клик по превью:", x, y);
      const p = await getMeituPreview();
      if (macro.steps.length && (macro.width !== p.width || macro.height !== p.height))
        throw new Error("Размер окна изменился. Очистите макрос и запишите заново.");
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
      setBusy(false);
    }
  };
  const run = async () => {
    setBusy(true);
    setError("");
    try {
      console.log("[Apricot][scenario] запуск макроса:", macro.steps.length, "шагов");
      await replayMeituMacro(enabledSteps(macro), macro.width, macro.height);
      await refresh();
    } catch (e) {
      console.error("[Apricot][scenario] макрос не выполнился:", e);
      setError(String(e));
    } finally {
      setBusy(false);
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
    <div className="flex h-[min(46rem,calc(100vh-16rem))] min-h-[30rem] min-w-0 flex-col gap-4 p-4 max-md:h-auto">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-40 flex-1">
          <StudioButton
            label={started ? "Открыть фото заново" : "Открыть фото в Meitu"}
            disabled={busy || (processing && !started)}
            onClick={() => void open()}
          />
        </div>
        <div className="w-44 shrink-0">
          <StudioButton
            label="Запустить сценарий"
            disabled={!started || busy || !macro.steps.length}
            onClick={() => void run()}
          />
        </div>
        <div className="w-44 shrink-0">
          <StudioButton
            label="Диагностика ADB"
            variant="secondary"
            disabled={busy}
            onClick={() => void diagnose()}
          />
        </div>
      </div>
      {diagnostics && (
        <div className="rounded-lg bg-black/30 p-4 text-xs text-white/60 tabular-nums">
          <div>
            ADB: {diagnostics.adbReady ? "подключён" : "НЕ подключён"} · {diagnostics.adbTarget}
          </div>
          <div>
            WSA: {diagnostics.wsaRunning ? "запущен" : "НЕ запущен"} · Meitu PID:{" "}
            {diagnostics.meituPid || "—"}
          </div>
          {diagnostics.adbConnectError && (
            <div className="mt-2 break-words">connect: {diagnostics.adbConnectError}</div>
          )}
        </div>
      )}
      {error && (
        <p role="alert" className="break-words text-xs text-red-400">
          {error}
        </p>
      )}
      <div className="grid min-h-0 flex-1 grid-cols-[220px_minmax(0,1fr)_320px] gap-4 max-lg:grid-cols-[200px_minmax(0,1fr)_280px] max-md:grid-cols-1">
        <section className="flex min-h-0 min-w-0 flex-col gap-3 overflow-y-auto rounded-xl border border-white/[0.08] p-3 max-md:overflow-visible">
          <h2 className="text-sm font-medium">Сценарии</h2>
          <StudioTextInput
            value={name}
            onChange={setName}
            placeholder={selected ? "Название нового сценария или новое имя" : "Название сценария"}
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
              <div
                key={item.id}
                className="rounded-lg border border-white/10 bg-white/[0.03] p-2"
              >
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
                  }}
                  onMove={(other) => move(other, index)}
                />
                <div className="mt-2 px-1 text-xs text-white/50 tabular-nums">
                  {item.steps.length} действий
                </div>
              </div>
            ))}
            {!macros.length && <p className="text-xs text-white/40">Сценариев пока нет</p>}
          </div>
          {selected && (
            <StudioButton
              label="Новый сценарий"
              variant="secondary"
              disabled={busy}
              onClick={() => {
                setSelectedId(null);
                setDraft(emptyMacro());
                setName("");
                cancelRenameStep();
              }}
            />
          )}
        </section>
        <section className="flex min-h-0 min-w-0 flex-col gap-3 overflow-y-auto rounded-xl border border-white/[0.08] p-3 max-md:overflow-visible">
          <div>
            <h2 className="truncate text-sm font-medium">{selected?.name ?? "Новый сценарий"}</h2>
            <p className="mt-1 text-xs text-white/50 tabular-nums">
              {macro.steps.length} действий · {macro.width} × {macro.height}
            </p>
          </div>
          <StudioSlider
            label="Задержка для нового клика"
            value={delay}
            min={0}
            max={10000}
            step={250}
            unit=" мс"
            onChange={setDelay}
          />
          <div className="flex flex-wrap gap-2">
            <div className="min-w-40 flex-1">
              <StudioButton
                label="Сохранить как новый сценарий"
                variant="secondary"
                disabled={busy || !macro.steps.length || !!selected || !name.trim()}
                onClick={create}
              />
            </div>
            <div className="min-w-32 flex-1">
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
          <div className="flex flex-col gap-3">
            {macro.steps.map((step, index) => (
              <div
                key={step.id}
                className="flex min-w-0 flex-col gap-2 rounded-lg border border-white/10 bg-white/[0.03] p-3"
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
                    onMove={(from) =>
                      setMacro((m) => {
                        if (from < 0 || from >= m.steps.length) return m;
                        const steps = [...m.steps];
                        const [item] = steps.splice(from, 1);
                        steps.splice(index, 0, item);
                        return { ...m, steps };
                      })
                    }
                  />
                )}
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
                <StudioButton
                  label="Удалить клик"
                  variant="secondary"
                  disabled={busy}
                  onClick={() => {
                    if (editingStepId === step.id) cancelRenameStep();
                    setMacro((m) => ({
                      ...m,
                      steps: m.steps.filter((item) => item.id !== step.id),
                    }));
                  }}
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
        <section className="flex min-h-0 min-w-0 flex-col gap-3 overflow-y-auto rounded-xl border border-white/[0.08] p-3 max-md:overflow-visible">
          <h2 className="text-sm font-medium">Превью Meitu</h2>
          <div className="flex min-h-0 flex-1 items-start justify-center">
            {src && started ? (
              <StudioImageSurface
                src={src}
                points={macro.steps}
                disabled={busy}
                loading={busy}
                onPoint={(x, y) => void click(x, y)}
              />
            ) : (
              <div className="relative flex aspect-[374/805] h-full max-h-full items-center justify-center overflow-hidden rounded-lg bg-black/30 text-xs text-white/40">
                {busy && <StudioLoadingGradient />}
                <span className={busy ? "blur-sm" : ""}>
                  {busy ? "Запуск Meitu…" : "Здесь появится Meitu"}
                </span>
              </div>
            )}
          </div>
          <div className="grid grid-cols-2 gap-2">
            <StudioButton
              label="Обновить превью"
              variant="secondary"
              disabled={!started || busy}
              onClick={() => void refresh().catch((e) => setError(String(e)))}
            />
            {started && (
              <StudioButton
                label="Закрыть Meitu"
                variant="secondary"
                disabled={busy}
                onClick={() => void close()}
              />
            )}
          </div>
        </section>
      </div>
    </div>
  );
};
