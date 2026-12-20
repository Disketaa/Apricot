import { MAX_MEITU_WORKERS, setMeituVisualTrace } from "@shared/lib/tauri";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import { StudioButton, StudioKnob, StudioToggle } from "@shared/ui";
import { Bird, Cat, Dog, Fish, type LucideIcon, Rabbit, Rat, Squirrel, Turtle } from "lucide-react";
import { useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  appliedChainSignature,
  canApplyProjectMacroChain,
  EMPTY_MACRO_CHAIN,
} from "./projectMacroModel";
import { runProjectScenarios } from "./runProjectScenarios";

export const WORKER_ANIMALS: { icon: LucideIcon; color: string }[] = [
  { icon: Rabbit, color: STUDIO_ACCENTS.apricot },
  { icon: Cat, color: STUDIO_ACCENTS.rose },
  { icon: Dog, color: STUDIO_ACCENTS.sky },
  { icon: Bird, color: STUDIO_ACCENTS.mint },
  { icon: Fish, color: STUDIO_ACCENTS.apricot },
  { icon: Turtle, color: STUDIO_ACCENTS.rose },
  { icon: Squirrel, color: STUDIO_ACCENTS.sky },
  { icon: Rat, color: STUDIO_ACCENTS.mint },
];

export function ProjectApplyAction() {
  const batchAbort = useRef<AbortController | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [starting, setStarting] = useState(false);
  const [resultMessage, setResultMessage] = useState("");
  const [activeWorkers, setActiveWorkers] = useState(0);
  const [workerCount, setWorkerCount] = useState(() => {
    const stored = Number(localStorage.getItem("apricot.projectMacroWorkers"));
    return Number.isInteger(stored) && stored >= 1 && stored <= MAX_MEITU_WORKERS ? stored : 1;
  });
  const [popupVisible, setPopupVisible] = useState(false);
  const [visualTrace, setVisualTrace] = useState(false);
  const popupTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const AnimalIcon = WORKER_ANIMALS[workerCount - 1]?.icon ?? Rat;
  const animalColor = WORKER_ANIMALS[workerCount - 1]?.color ?? STUDIO_ACCENTS.neutral;
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const photos = useEditorStore((state) => state.photos);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const chain = useEditorStore(
    (state) => (activePhotoId && state.recipes[activePhotoId]?.macroChain) || EMPTY_MACRO_CHAIN
  );
  const signature = chain.length ? appliedChainSignature(chain) : "";
  const hasEligiblePhoto = photos.some(
    (photo) => selectedIds.includes(photo.id) && canApplyProjectMacroChain(photo, signature)
  );
  const canApply =
    activePhotoId !== null &&
    chain.length > 0 &&
    hasEligiblePhoto &&
    !isProcessing &&
    !isUpdatingPhotos;

  return (
    <div className="flex min-w-0 items-center gap-3" aria-busy={starting || isProcessing}>
      <div className="relative shrink-0">
        {popupVisible && (
          <span
            role="status"
            className="pointer-events-none absolute -top-9 left-1/2 z-50 flex -translate-x-1/2 items-center gap-1 rounded-lg border border-white/[0.12] bg-[#1C1C1E]/90 px-2 py-1 text-xs text-white/80 shadow-lg backdrop-blur-xl tabular-nums"
          >
            <AnimalIcon size={14} strokeWidth={1.5} color={animalColor} aria-hidden="true" />
            {workerCount}
          </span>
        )}
        <StudioKnob
          label="Параллельная обработка"
          value={workerCount}
          min={1}
          max={MAX_MEITU_WORKERS}
          step={1}
          accent="apricot"
          disabled={isProcessing || batchAbort.current !== null}
          inline={{
            icon: <AnimalIcon size={16} strokeWidth={1.5} color={animalColor} aria-hidden="true" />,
            text: String(workerCount),
            title: null,
          }}
          onChange={(value) => {
            setWorkerCount(value);
            localStorage.setItem("apricot.projectMacroWorkers", String(value));
            setPopupVisible(true);
            if (popupTimer.current !== null) clearTimeout(popupTimer.current);
            popupTimer.current = setTimeout(() => setPopupVisible(false), 900);
          }}
        />
      </div>
      {import.meta.env.DEV && (
        <fieldset className="w-32 shrink-0" disabled={isProcessing || batchAbort.current !== null}>
          <StudioToggle label="Visual Trace" checked={visualTrace} onChange={setVisualTrace} />
        </fieldset>
      )}
      {starting && (
        <span role="status" className="shrink-0 text-xs text-white/70">
          Подготовка обработки…
        </span>
      )}
      {isProcessing && batchAbort.current && (
        <span role="status" className="shrink-0 text-xs tabular-nums">
          Активно: {activeWorkers}
        </span>
      )}
      {resultMessage && (
        <span
          role="status"
          className="max-w-64 truncate text-xs text-white/60 tabular-nums"
          title={resultMessage}
        >
          {resultMessage}
        </span>
      )}
      <div className="shrink-0">
        <StudioButton
          label={
            cancelling
              ? "Завершение кадра…"
              : batchAbort.current
                ? "Остановить после кадра"
                : isProcessing
                  ? "Обработка…"
                  : "Применить"
          }
          description={
            hasEligiblePhoto
              ? "Запустить выбранные сценарии и сохранить результаты"
              : "Сценарии уже применены к выбранным фото"
          }
          variant="secondary"
          accent="apricot"
          disabled={(!canApply && !batchAbort.current) || cancelling}
          onClick={async () => {
            if (batchAbort.current) {
              batchAbort.current.abort();
              setCancelling(true);
              return;
            }
            if (!canApply || !activePhotoId) return;
            const controller = new AbortController();
            batchAbort.current = controller;
            setStarting(true);
            setActiveWorkers(0);
            setResultMessage("");
            try {
              if (import.meta.env.DEV && visualTrace) await setMeituVisualTrace(true);
              const result = await runProjectScenarios(
                activePhotoId,
                workerCount,
                controller.signal,
                setActiveWorkers
              );
              const summary = `${result.cancelled ? "Обработка остановлена. " : ""}Сохранено фото: ${result.saved} из ${result.total}`;
              setResultMessage(
                result.failures.length ? `${summary}. ${result.failures[0]}` : summary
              );
            } catch (error) {
              setResultMessage(error instanceof Error ? error.message : String(error));
            } finally {
              if (import.meta.env.DEV && visualTrace) {
                await setMeituVisualTrace(false).catch((error: unknown) =>
                  setResultMessage(`Не удалось выключить Visual Trace: ${String(error)}`)
                );
              }
              batchAbort.current = null;
              setStarting(false);
              setCancelling(false);
            }
          }}
        />
      </div>
    </div>
  );
}
