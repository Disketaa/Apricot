import { StudioTimedProgress } from "@shared/ui";

import {
  getProcessingBatchView,
  getProcessingPhotoView,
  type ProcessingStage,
} from "./processingProgress";
import { useProcessingProgress } from "./useProcessingProgress";

const STAGE_LABELS: Record<ProcessingStage, string> = {
  queued: "В очереди",
  preparing: "Подготовка",
  processing: "Обработка",
  recovering: "Восстановление",
  exporting: "Сохранение",
  completed: "Завершено",
  failed: "Ошибка",
};

function etaLabel(seconds: number | undefined) {
  return seconds === undefined ? "ETA недоступна" : `≈ ${seconds} сек`;
}

export function ProcessingProgressSummary() {
  const { isProcessing, photoId, snapshot } = useProcessingProgress();
  if (!isProcessing) return null;

  const current = photoId ? getProcessingPhotoView(snapshot, photoId) : null;
  const batch = getProcessingBatchView(snapshot);
  const currentPercent = current?.percent;
  const currentEta = current?.etaSeconds;
  const batchPercent = batch?.percent;
  const batchEta = batch?.etaSeconds;
  const currentPhoto = snapshot.photos.find((photo) => photo.id === photoId);

  return (
    <div className="grid gap-3" aria-live="polite">
      <section className="grid gap-2" aria-label="Прогресс текущего фото">
        <div className="flex items-center justify-between gap-3 text-xs">
          <span className="truncate font-medium text-white/85">
            {current?.stageLabel ?? STAGE_LABELS[current?.stage ?? "processing"]}
          </span>
          <span className="shrink-0 text-white/55 tabular-nums">
            {currentPercent === undefined ? "—" : `${Math.round(currentPercent)}%`}
          </span>
        </div>
        <StudioTimedProgress
          durationMs={1200}
          percent={currentPercent}
          indeterminate={currentPercent === undefined || currentEta === undefined}
          label="Прогресс текущего фото"
        />
        <div className="flex items-center justify-between gap-3 text-[11px] text-white/50 tabular-nums">
          <span className="truncate">{currentPhoto?.name ?? "Фото еще не назначено"}</span>
          <span className="shrink-0">{etaLabel(currentEta)}</span>
        </div>
      </section>
      <section
        className="grid gap-2 border-t border-white/[0.08] pt-3"
        aria-label="Прогресс пакета"
      >
        <div className="flex items-center justify-between gap-3 text-xs">
          <span className="font-medium text-white/85">
            {batch?.stage === "completed"
              ? STAGE_LABELS.completed
              : (batch?.stageLabel ?? STAGE_LABELS[batch?.stage ?? "processing"])}
          </span>
          <span className="shrink-0 text-white/55 tabular-nums">
            {batch?.current ?? "—"} / {batch?.total ?? "—"}
          </span>
        </div>
        <StudioTimedProgress
          durationMs={1600}
          percent={batchPercent}
          indeterminate={batchPercent === undefined || batchEta === undefined}
          label="Прогресс всего пакета"
        />
        <div className="flex items-center justify-between gap-3 text-[11px] text-white/50 tabular-nums">
          <span>Обработано фото</span>
          <span className="shrink-0">
            {batchPercent === undefined ? "—" : `${Math.round(batchPercent)}%`} ·{" "}
            {etaLabel(batchEta)}
          </span>
        </div>
      </section>
    </div>
  );
}
