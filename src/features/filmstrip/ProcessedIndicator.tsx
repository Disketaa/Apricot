import {
  getProcessingPhotoView,
  type ProcessingPhotoView,
  type ProcessingStage,
} from "@features/project-macros/processingProgress";
import { useProcessingProgress } from "@features/project-macros/useProcessingProgress";
import type { PhotoItem } from "@shared/types";

const STAGE_LABELS: Record<ProcessingStage, string> = {
  queued: "В очереди",
  preparing: "Подготовка",
  processing: "Обработка",
  recovering: "Восстановление",
  exporting: "Сохранение",
  completed: "Обработано",
  failed: "Ошибка",
};

export function ActiveProcessedIndicator({ photo }: { photo: PhotoItem }) {
  const { snapshot } = useProcessingProgress();
  return <ProcessedIndicator photo={photo} view={getProcessingPhotoView(snapshot, photo.id)} />;
}

export function ProcessedIndicator({
  photo,
  view,
}: {
  photo: PhotoItem;
  view: ProcessingPhotoView | null;
}) {
  if (!view && !photo.processedPath) return null;
  if (!view || view.stage === "completed") {
    return <span className="processed-indicator" aria-label="Обработано" role="img" />;
  }
  const label = view.stageLabel ?? STAGE_LABELS[view.stage];
  return (
    <div
      className="pointer-events-none absolute inset-0 z-10 grid place-items-center overflow-hidden rounded-lg"
      role="status"
      aria-label={`${label}: ${photo.name}`}
    >
      {view.stage !== "failed" && (
        <span className="rounded bg-[#1C1C1E]/90 px-1.5 py-0.5 text-[10px] text-white/90 tabular-nums">
          {view.percent !== undefined ? `${Math.round(view.percent)}%` : "…"}
        </span>
      )}
    </div>
  );
}
