import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { loadMacros } from "@features/meitu/macroModel";
import { MAX_MEITU_WORKERS } from "@shared/lib/tauri";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import type { PhotoItem } from "@shared/types";
import { StudioButton, StudioSection, StudioSlider } from "@shared/ui";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Play, Smartphone, Square } from "lucide-react";
import { useEffect, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const WORKERS_STORAGE_KEY = "apricot.benchmarkWorkers";

const loadWorkerCount = (): number => {
  try {
    const stored = Number(localStorage.getItem(WORKERS_STORAGE_KEY));
    return Number.isInteger(stored) && stored >= 1 && stored <= MAX_MEITU_WORKERS ? stored : 1;
  } catch {
    return 1;
  }
};

const saveWorkerCount = (value: number): void => {
  try {
    localStorage.setItem(WORKERS_STORAGE_KEY, String(value));
  } catch {
    // Storage unavailable — the value stays in memory only.
  }
};

export function BenchmarkWorkspace() {
  const photos = useEditorStore((state) => state.photos);
  const processing = useEditorStore((state) => state.isProcessing);
  const [scenarios] = useState(loadMacros);
  const [scenarioId, setScenarioId] = useState<string | null>(null);
  const [referencePhotoId, setReferencePhotoId] = useState<string | null>(null);
  const [workerCount, setWorkerCount] = useState(loadWorkerCount);
  const [running, setRunning] = useState(false);

  useEffect(() => {
    saveWorkerCount(workerCount);
  }, [workerCount]);

  useEffect(() => {
    if (referencePhotoId && !photos.some((photo) => photo.id === referencePhotoId))
      setReferencePhotoId(null);
  }, [photos, referencePhotoId]);

  useEffect(() => {
    if (scenarioId && !scenarios.some((scenario) => scenario.id === scenarioId))
      setScenarioId(null);
  }, [scenarios, scenarioId]);

  const referencePhoto = photos.find((photo) => photo.id === referencePhotoId) ?? null;
  const canStart = Boolean(scenarioId && referencePhoto) && !processing && !running;
  const controlsDisabled = processing || running;

  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-6">
      <header className="flex flex-col gap-1">
        <span className="text-xs font-medium tracking-wide text-white/40">APRICOT / БЕНЧМАРК</span>
        <h1 className="text-2xl font-semibold text-white">Замер сценария</h1>
        <p className="text-sm text-white/60">
          Выберите сценарий и эталонное фото, затем запустите замер на нескольких профилях Meitu.
        </p>
      </header>

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
        <StudioSection title="Сценарий" defaultOpen>
          {scenarios.length === 0 ? (
            <p className="px-1 py-2 text-xs text-white/50">
              Сохранённых сценариев нет. Создайте сценарий во вкладке «Сценарии».
            </p>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(72px,1fr))] gap-2">
              {scenarios.map((scenario) => {
                const appearance = resolveMacroAppearance(scenario.appearance);
                const selected = scenario.id === scenarioId;
                return (
                  <div
                    key={scenario.id}
                    className="relative min-w-0 max-w-28"
                    style={studioAccentStyle(appearance.color)}
                  >
                    <StudioButton
                      label={scenario.name}
                      pressed={selected}
                      active={selected}
                      muted={!selected}
                      icon={MACRO_ICONS[appearance.icon].icon}
                      accent={appearance.color}
                      variant="secondary"
                      tile
                      disabled={controlsDisabled}
                      onClick={() => setScenarioId(selected ? null : scenario.id)}
                    />
                  </div>
                );
              })}
            </div>
          )}
        </StudioSection>

        <div className="flex flex-col gap-6">
          <StudioSection title="Эталонное фото" defaultOpen>
            {photos.length === 0 ? (
              <p className="px-1 py-2 text-xs text-white/50">В открытом проекте нет фотографий.</p>
            ) : (
              <div className="grid max-h-64 grid-cols-[repeat(auto-fill,minmax(72px,1fr))] gap-2 overflow-y-auto">
                {photos.map((photo) => (
                  <PhotoReferenceTile
                    key={photo.id}
                    photo={photo}
                    selected={photo.id === referencePhotoId}
                    disabled={controlsDisabled}
                    onSelect={() =>
                      setReferencePhotoId(photo.id === referencePhotoId ? null : photo.id)
                    }
                  />
                ))}
              </div>
            )}
          </StudioSection>

          <StudioSection title="Запуск" defaultOpen>
            <StudioSlider
              label="Воркеры"
              value={workerCount}
              min={1}
              max={MAX_MEITU_WORKERS}
              defaultValue={1}
              disabled={controlsDisabled}
              onChange={setWorkerCount}
            />
            <div className="mt-2 grid grid-cols-2 gap-2">
              <StudioButton
                label="Запустить"
                icon={Play}
                variant="primary"
                disabled={!canStart}
                onClick={() => setRunning(true)}
              />
              <StudioButton
                label="Отмена"
                icon={Square}
                variant="destructive"
                disabled={!running}
                onClick={() => setRunning(false)}
              />
            </div>
            <p className="text-xs text-white/50 tabular-nums" role="status">
              {running
                ? `Замер идёт: ${workerCount} ${workerCount === 1 ? "воркер" : "воркеров"}`
                : "Ожидание запуска"}
            </p>
          </StudioSection>
        </div>
      </div>

      <StudioSection title="Превью воркеров" defaultOpen>
        <div className="grid grid-cols-[repeat(auto-fill,minmax(96px,1fr))] gap-4">
          {Array.from({ length: workerCount }, (_, index) => (
            <WorkerPortraitPlaceholder
              key={index}
              index={index + 1}
              running={running}
              referenceThumbnailSrc={
                referencePhoto?.thumbnailPath ? convertFileSrc(referencePhoto.thumbnailPath) : null
              }
            />
          ))}
        </div>
      </StudioSection>
    </div>
  );
}

function PhotoReferenceTile({
  photo,
  selected,
  disabled,
  onSelect,
}: {
  photo: PhotoItem;
  selected: boolean;
  disabled: boolean;
  onSelect: () => void;
}) {
  return (
    <StudioButton
      label={photo.name}
      pressed={selected}
      active={selected}
      muted={!selected}
      variant="secondary"
      tile
      disabled={disabled}
      onClick={onSelect}
    />
  );
}

function WorkerPortraitPlaceholder({
  index,
  running,
  referenceThumbnailSrc,
}: {
  index: number;
  running: boolean;
  referenceThumbnailSrc: string | null;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div
        className={`relative aspect-[9/16] w-full overflow-hidden rounded-[8px] bg-[#1C1C1E] ring-1 ring-inset ${
          running ? "ring-[#FB9F3A]/60" : "ring-white/[0.08]"
        }`}
      >
        {referenceThumbnailSrc ? (
          <img
            src={referenceThumbnailSrc}
            alt=""
            draggable={false}
            className="h-full w-full object-cover opacity-50"
          />
        ) : (
          <div className="flex h-full w-full flex-col items-center justify-center gap-2 text-white/30">
            <Smartphone size={32} strokeWidth={1.5} />
          </div>
        )}
        <span className="absolute top-2 left-2 rounded-full bg-black/60 px-2 py-0.5 text-[11px] font-medium text-white/80 tabular-nums">
          {`Воркер ${index}`}
        </span>
      </div>
    </div>
  );
}
