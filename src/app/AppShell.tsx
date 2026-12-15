import { Filmstrip } from "@features/filmstrip/Filmstrip";
import { Inspector } from "@features/inspector/Inspector";
import { Viewport } from "@features/viewport/Viewport";
import {
  ensureMeituLaunched,
  onMeituProgress,
  openPhotoInMeitu,
  pickPhoto,
  saveMeituPhoto,
} from "@shared/lib/tauri";
import type { ViewMode } from "@shared/types";
import { type SegmentedOption, StudioIconButton, StudioSegmentedControl } from "@shared/ui";
import { Download, FolderOpen, Sparkles } from "lucide-react";
import React, { useEffect, useRef } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const VIEW_MODE_OPTIONS: SegmentedOption<ViewMode>[] = [
  { value: "after", label: "После" },
  { value: "before", label: "До" },
  { value: "split", label: "Сравнение" },
];

export const AppShell: React.FC = () => {
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const activeToolId = useEditorStore((state) => state.activeToolId);
  const viewMode = useEditorStore((state) => state.viewMode);
  const setActiveToolId = useEditorStore((state) => state.setActiveToolId);
  const setPhotos = useEditorStore((state) => state.setPhotos);
  const setProcessedPath = useEditorStore((state) => state.setProcessedPath);
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const addLog = useEditorStore((state) => state.addLog);
  const setProcessing = useEditorStore((state) => state.setProcessing);
  const setProgress = useEditorStore((state) => state.setProgress);
  const autoLaunchStartedRef = useRef(false);

  useEffect(() => {
    const unlistenPromise = onMeituProgress((progress) => {
      setProgress(progress);
    });

    if (!autoLaunchStartedRef.current) {
      autoLaunchStartedRef.current = true;
      void ensureMeituLaunched()
        .then((launched) => {
          if (launched) {
            addLog("Meitu был закрыт — выполнен автозапуск");
          }
        })
        .catch((err) => {
          addLog(`Автозапуск Meitu: ${err instanceof Error ? err.message : String(err)}`);
        });
    }

    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [addLog, setProgress]);

  const handleUploadPhoto = async () => {
    addLog("Открытие диалога выбора фото...");
    try {
      const photo = await pickPhoto();
      if (!photo) {
        addLog("Выбор фото отменён");
        return;
      }
      addLog(`Выбрано фото: ${photo.name}`);
      setPhotos([photo]);
      setProcessing(true, { stage: "Отправка в Meitu...", percent: 5, etaSeconds: 12 });

      const res = await openPhotoInMeitu(photo.path);
      res.logs.forEach((step) => addLog(step));
      if (res.processedPath) {
        setProcessedPath(photo.id, res.processedPath);
      }
    } catch (err) {
      addLog(`Ошибка: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setProcessing(false);
    }
  };

  const handleSavePhoto = async () => {
    addLog("Сохранение результата из Meitu...");
    setProcessing(true, { stage: "Сохранение результата...", percent: 75, etaSeconds: 2 });
    try {
      const res = await saveMeituPhoto();
      res.logs.forEach((step) => addLog(step));
      if (activePhotoId && res.processedPath) {
        setProcessedPath(activePhotoId, res.processedPath);
      }
    } catch (err) {
      addLog(`Ошибка сохранения: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setProcessing(false);
    }
  };

  const activeIndex = photos.findIndex((p) => p.id === activePhotoId);
  const counterText =
    photos.length > 0 && activeIndex >= 0 ? `${activeIndex + 1} / ${photos.length}` : "0 / 0";

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#111113] text-white select-none">
      {/* Top Toolbar (44px) */}
      <header className="flex h-11 w-full shrink-0 items-center justify-between border-b border-white/[0.08] bg-[#1C1C1E]/85 px-2 backdrop-blur-xl">
        <div className="flex items-center gap-3">
          <StudioIconButton icon={FolderOpen} label="Загрузить фото" onClick={handleUploadPhoto} />
          <span className="text-[12px] font-medium text-white/60 tabular-nums">{counterText}</span>
        </div>

        <StudioSegmentedControl
          options={VIEW_MODE_OPTIONS}
          value={viewMode}
          onChange={setViewMode}
        />

        <div className="flex items-center gap-2">
          <StudioIconButton icon={Download} label="Сохранить из Meitu" onClick={handleSavePhoto} />
        </div>
      </header>

      {/* Middle Workspace */}
      <div className="flex min-h-0 flex-1">
        {/* Left Tool Dock (48px) */}
        <nav className="flex w-12 shrink-0 flex-col items-center gap-2 border-r border-white/[0.08] bg-[#1C1C1E]/85 py-2 backdrop-blur-xl">
          <StudioIconButton
            icon={Sparkles}
            label="Meitu"
            active={activeToolId === "meitu"}
            onClick={() => setActiveToolId("meitu")}
          />
        </nav>

        {/* Center Viewport */}
        <Viewport />

        {/* Right Inspector (280px) */}
        <Inspector />
      </div>

      {/* Bottom Filmstrip (96px) */}
      <Filmstrip />
    </div>
  );
};
