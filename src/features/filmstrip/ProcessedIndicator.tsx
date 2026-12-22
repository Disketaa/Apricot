import {
  getProcessingPhotoView,
  type ProcessingStage,
} from "@features/project-macros/processingProgress";
import { useProcessingProgress } from "@features/project-macros/useProcessingProgress";
import { StudioLoadingGradient, StudioTimedProgress } from "@shared/ui";

const STAGE_LABELS: Record<ProcessingStage, string> = {
  queued: "В очереди",
  preparing: "Подготовка",
  processing: "Обработка",
  recovering: "Восстановление",
  exporting: "Сохранение",
  completed: "Обработано",
  failed: "Ошибка",
};

function CompletedOutline() {
  return <span className="processed-indicator" aria-label="Обработано" role="img" />;
}

export function ProcessedIndicator({ photoId }: { photoId: string }) {
  const { isProcessing, snapshot } = useProcessingProgress();
  const view = isProcessing ? getProcessingPhotoView(snapshot, photoId) : null;
  const photo = snapshot.photos.find((item) => item.id === photoId);

  if (!view) return photo?.processedPath ? <CompletedOutline /> : null;
  if (view.stage === "completed") return <CompletedOutline />;

  const showLoading = view.stage !== "queued" && view.stage !== "failed";
  const label = view.stageLabel ?? STAGE_LABELS[view.stage];

  return (
    <div
      className="pointer-events-none absolute inset-0 z-10 overflow-hidden rounded-lg"
      role="status"
      aria-label={`${label}: ${photo?.name ?? photoId}`}
    >
      {showLoading && <StudioLoadingGradient bandClassName="w-[140%] via-white/[0.12]" />}
      <div className="absolute inset-0 flex flex-col items-center justify-center gap-1">
        <span className="rounded bg-[#1C1C1E]/80 px-1.5 py-0.5 text-[10px] text-white/90 backdrop-blur-xl tabular-nums">
          {view.percent === undefined ? "—" : `${Math.round(view.percent)}%`}
        </span>
      </div>
      {view.stage !== "queued" && view.stage !== "failed" && (
        <StudioTimedProgress
          durationMs={1400}
          percent={view.percent}
          indeterminate={view.percent === undefined}
          label={`Прогресс фото ${photo?.name ?? photoId}`}
        />
      )}
    </div>
  );
}
