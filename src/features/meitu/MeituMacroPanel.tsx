import {
  type BridgeStatus,
  checkBridgeStatus,
  getMacroReferencePhoto,
  getMeituPreview,
  type MeituMacroStep,
  openPhotoInMeitu,
  replayMeituMacro,
  stopMeitu,
  tapMeituPreview,
} from "@shared/lib/tauri";
import {
  StudioButton,
  StudioImageSurface,
  StudioSlider,
  StudioSortableRow,
  StudioTextInput,
} from "@shared/ui";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

interface Macro {
  width: number;
  height: number;
  steps: MeituMacroStep[];
}
interface NamedMacro extends Macro {
  id: string;
  name: string;
}
const STORAGE_KEY = "apricot:meitu-macros";
const emptyMacro = (): Macro => ({ width: 0, height: 0, steps: [] });
function loadMacros(): NamedMacro[] {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved !== null) {
      const parsed = JSON.parse(saved);
      return Array.isArray(parsed) ? parsed : [];
    }
    const legacy = JSON.parse(
      localStorage.getItem("apricot:meitu-macro") || "null"
    ) as Macro | null;
    return legacy?.steps?.length ? [{ ...legacy, id: crypto.randomUUID(), name: "Макрос 1" }] : [];
  } catch {
    return [];
  }
}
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
    localStorage.setItem(STORAGE_KEY, JSON.stringify(macros));
  }, [macros]);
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
  const url = useRef("");
  const lastBytes = useRef<Uint8Array<ArrayBuffer> | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  useEffect(
    () => () => {
      if (url.current) URL.revokeObjectURL(url.current);
    },
    []
  );
  const refresh = async (indicate = false) => {
    if (indicate) setRefreshing(true);
    try {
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
      if (!indicate) setRefreshing(true);
      setSrc(next);
      return p;
    } finally {
      setRefreshing(false);
    }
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
      const p = await refresh(true);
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
        steps: [...m.steps, { x, y, delayMs: delay }],
      }));
      await refresh(true);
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
      await replayMeituMacro(macro.steps, macro.width, macro.height);
      await refresh(true);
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
    <div className="flex flex-col gap-8 p-6">
      <section className="flex flex-col gap-4">
        <div>
          <h2 className="text-base font-medium">Сценарии</h2>
          <p className="mt-1 text-xs text-white/50">
            Создавайте и упорядочивайте сценарии обработки.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <div className="min-w-48 flex-1">
            <StudioTextInput
              value={name}
              onChange={setName}
              placeholder={
                selected ? "Название нового сценария или новое имя" : "Название сценария"
              }
            />
          </div>
          <div className="w-40">
            <StudioButton label="Создать" disabled={busy || !name.trim()} onClick={create} />
          </div>
          {selected && (
            <div className="w-40">
              <StudioButton
                label="Переименовать"
                variant="secondary"
                disabled={busy || !name.trim()}
                onClick={rename}
              />
            </div>
          )}
        </div>
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
          {macros.map((item, index) => (
            <div key={item.id} className="rounded-xl border border-white/10 bg-[#242426] p-4">
              <StudioSortableRow
                index={index}
                label={item.name}
                selected={item.id === selectedId}
                disabled={busy}
                first={index === 0}
                last={index === macros.length - 1}
                onSelect={() => setSelectedId(item.id)}
                onMove={(other) => move(other, index)}
              />
              <div className="mt-4 text-xs text-white/50 tabular-nums">
                {item.steps.length} действий
              </div>
            </div>
          ))}
        </div>
        {selected && (
          <div className="w-40">
            <StudioButton
              label="Новый сценарий"
              variant="secondary"
              disabled={busy}
              onClick={() => {
                setSelectedId(null);
                setDraft(emptyMacro());
                setName("");
              }}
            />
          </div>
        )}
      </section>
      <div className="grid min-w-0 grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1.5fr)_minmax(260px,1fr)]">
        <section className="flex min-w-0 flex-col gap-4 rounded-xl border border-white/10 bg-[#242426] p-4">
          <div>
            <h2 className="text-sm font-medium">Превью Meitu</h2>
            <p className="mt-1 text-xs text-white/50">
              Откройте фото и нажимайте на превью, чтобы записывать действия.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <div className="min-w-48 flex-1">
              <StudioButton
                label={started ? "Открыть фото заново" : "Открыть фото в Meitu"}
                disabled={busy || (processing && !started)}
                onClick={() => void open()}
              />
            </div>
            <div className="w-40">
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
          {src && started ? (
            <StudioImageSurface
              src={src}
              points={macro.steps}
              disabled={busy}
              loading={refreshing}
              onPoint={(x, y) => void click(x, y)}
            />
          ) : (
            <div className="flex aspect-video items-center justify-center rounded-lg bg-black/30 text-xs text-white/40">
              Здесь появится Meitu
            </div>
          )}
          <div className="grid grid-cols-2 gap-2">
            <StudioButton
              label="Обновить превью"
              variant="secondary"
              disabled={!started || busy}
              onClick={() => void refresh(true).catch((e) => setError(String(e)))}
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
        <section className="flex min-w-0 flex-col gap-4 rounded-xl border border-white/10 bg-[#242426] p-4">
          <div>
            <h2 className="text-sm font-medium">{selected?.name ?? "Новый сценарий"}</h2>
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
          <StudioButton
            label="Запустить сценарий"
            disabled={!started || busy || !macro.steps.length}
            onClick={() => void run()}
          />
          <StudioButton
            label="Сохранить как новый сценарий"
            variant="secondary"
            disabled={busy || !macro.steps.length || !!selected || !name.trim()}
            onClick={create}
          />
          <StudioButton
            label="Очистить шаги"
            variant="secondary"
            disabled={busy || !macro.steps.length}
            onClick={() => setMacro(() => emptyMacro())}
          />
          {error && (
            <p role="alert" className="break-words text-xs text-red-400">
              {error}
            </p>
          )}
        </section>
      </div>
      <section className="flex flex-col gap-4">
        <div>
          <h2 className="text-base font-medium">Действия</h2>
          <p className="mt-1 text-xs text-white/50">Меняйте порядок и задержку каждого клика.</p>
        </div>
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
          {macro.steps.map((step, index) => (
            <div key={index} className="rounded-xl border border-white/10 bg-[#242426] p-4">
              <StudioSortableRow
                index={index}
                label={`Клик ${index + 1}`}
                selected={false}
                disabled={busy}
                first={index === 0}
                last={index === macro.steps.length - 1}
                onSelect={() => {}}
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
                    steps: m.steps.map((item, i) =>
                      i === index ? { ...item, delayMs: value } : item
                    ),
                  }))
                }
              />
              <StudioButton
                label="Удалить клик"
                variant="secondary"
                disabled={busy}
                onClick={() =>
                  setMacro((m) => ({ ...m, steps: m.steps.filter((_, i) => i !== index) }))
                }
              />
            </div>
          ))}
        </div>
        {!macro.steps.length && (
          <div className="rounded-xl border border-dashed border-white/10 p-8 text-center text-xs text-white/40">
            Записанные клики появятся здесь
          </div>
        )}
      </section>
    </div>
  );
};
