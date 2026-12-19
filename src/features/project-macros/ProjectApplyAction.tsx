import { StudioButton, StudioSlider } from "@shared/ui";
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
  const [workerCount, setWorkerCount] = useState(() =>
    localStorage.getItem("apricot.projectMacroWorkers") === "2" ? 2 : 1
  );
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
    workerCount === 1 &&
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
          max={2}
          defaultValue={1}
          disabled={isProcessing || batchAbort.current !== null}
          onChange={(value) => {
            setWorkerCount(value);
            localStorage.setItem("apricot.projectMacroWorkers", String(value));
          }}
        />
      </div>
      {workerCount === 2 && (
        <span role="status" className="max-w-48 text-xs">
          Очередь для двух обработчиков пока недоступна.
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
            workerCount === 2
              ? "Для текущей очереди выберите одного обработчика"
              : hasEligiblePhoto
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
              const result = await runProjectScenarios(activePhotoId, controller.signal);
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
