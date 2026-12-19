import { MAX_MEITU_WORKERS, setMeituVisualTrace } from "@shared/lib/tauri";
import { StudioButton, StudioSlider, StudioToggle } from "@shared/ui";
import { useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  appliedChainSignature,
  canApplyProjectMacroChain,
  EMPTY_MACRO_CHAIN,
} from "./projectMacroModel";
import { runProjectScenarios } from "./runProjectScenarios";

export function ProjectApplyAction() {
  const batchAbort = useRef<AbortController | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [resultMessage, setResultMessage] = useState("");
  const [activeWorkers, setActiveWorkers] = useState(0);
  const [workerCount, setWorkerCount] = useState(() => {
    const stored = Number(localStorage.getItem("apricot.projectMacroWorkers"));
    return Number.isInteger(stored) && stored >= 1 && stored <= MAX_MEITU_WORKERS ? stored : 1;
  });
  const [visualTrace, setVisualTrace] = useState(false);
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
    <div className="flex min-w-0 items-center gap-3">
      <div className="w-44 shrink-0">
        <StudioSlider
          label="Параллельная обработка"
          value={workerCount}
          min={1}
          max={MAX_MEITU_WORKERS}
          defaultValue={1}
          disabled={isProcessing || batchAbort.current !== null}
          onChange={(value) => {
            setWorkerCount(value);
            localStorage.setItem("apricot.projectMacroWorkers", String(value));
          }}
        />
      </div>
      <div className="w-40 shrink-0">
        <StudioToggle label="Visual trace" checked={visualTrace} onChange={setVisualTrace} />
      </div>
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
            setResultMessage("");
            try {
              await setMeituVisualTrace(visualTrace);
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
              batchAbort.current = null;
              setCancelling(false);
            }
          }}
        />
      </div>
    </div>
  );
}
