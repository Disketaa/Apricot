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
    <div className="grid min-w-0 max-w-full gap-3" aria-live="polite">
      <section className="grid min-w-0 gap-2" aria-label="Прогресс текущего фото">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 text-xs">
          <span className="min-w-0 font-medium text-white/85">
            {current?.stageLabel ?? STAGE_LABELS[current?.stage ?? "processing"]}
          </span>
          <span className="text-white/55 tabular-nums">
            {currentPercent === undefined ? "—" : `${Math.round(currentPercent)}%`}
          </span>
        </div>
        <StudioTimedProgress
          durationMs={1200}
          percent={currentPercent}
          indeterminate={currentPercent === undefined}
          label="Прогресс текущего фото"
        />
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 text-[11px] text-white/50 tabular-nums">
          <span className="min-w-0 break-words">
            {currentPhoto?.name ?? "Фото еще не назначено"}
          </span>
          <span className="whitespace-nowrap">{etaLabel(currentEta)}</span>
        </div>
      </section>
      <section
        className="grid min-w-0 gap-2 border-t border-white/[0.08] pt-3"
        aria-label="Прогресс пакета"
      >
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 text-xs">
          <span className="min-w-0 font-medium text-white/85">
            {batch?.stage === "completed"
              ? STAGE_LABELS.completed
              : (batch?.stageLabel ?? STAGE_LABELS[batch?.stage ?? "processing"])}
          </span>
          <span className="text-white/55 tabular-nums">
            {batch?.current ?? "—"} / {batch?.total ?? "—"}
          </span>
        </div>
        <StudioTimedProgress
          durationMs={1600}
          percent={batchPercent}
          indeterminate={batchPercent === undefined}
          label="Прогресс всего пакета"
        />
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 text-[11px] text-white/50 tabular-nums">
          <span className="min-w-0">Обработано фото</span>
          <span className="whitespace-nowrap">
            {batchPercent === undefined ? "—" : `${Math.round(batchPercent)}%`} ·{" "}
            {etaLabel(batchEta)}
          </span>
        </div>
      </section>
    </div>
  );
}
