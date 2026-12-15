import { Filmstrip } from "@features/filmstrip/Filmstrip";
import { Inspector } from "@features/inspector/Inspector";
import { Viewport } from "@features/viewport/Viewport";
import { openPhotoInMeitu, pickPhoto } from "@shared/lib/tauri";
import type { ViewMode } from "@shared/types";
import {
  type SegmentedOption,
  StudioIconButton,
  StudioSegmentedControl,
} from "@shared/ui";
import { Download, FolderOpen, Sparkles } from "lucide-react";
import React from "react";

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
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const addLog = useEditorStore((state) => state.addLog);
  const retouchCoords = useEditorStore((state) => state.retouchCoords);

  const handleUploadPhoto = async () => {
    addLog("Открытие диалога выбора фото...");
    try {
      const photo = await pickPhoto();
      if (!photo) {
        addLog("Выбор фото отменён");
        return;
      }
      addLog(`Выбрано фото: ${photo.name} (${photo.path})`);
      setPhotos([photo]);
      addLog("Отправка фото в Meitu...");
      const steps = await openPhotoInMeitu(photo.path, retouchCoords.rx, retouchCoords.ry);
      steps.forEach((step) => addLog(step));
    } catch (err) {
      addLog(`Ошибка: ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const activeIndex = photos.findIndex((p) => p.id === activePhotoId);
  const counterText =
    photos.length > 0 && activeIndex >= 0 ? `${activeIndex + 1} / ${photos.length}` : "0 / 0";

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden select-none bg-[#111113] text-white">
      {/* Top Toolbar (44px) */}
      <header className="flex h-11 w-full shrink-0 items-center justify-between border-b border-white/[0.08] bg-[#1C1C1E] px-2">
        <div className="flex items-center gap-3">
          <StudioIconButton icon={FolderOpen} label="Загрузить фото" onClick={handleUploadPhoto} />
          <span className="tabular-nums text-[12px] font-medium text-white/60">
            {counterText}
          </span>
        </div>

        <StudioSegmentedControl
          options={VIEW_MODE_OPTIONS}
          value={viewMode}
          onChange={setViewMode}
        />

        <div className="flex items-center gap-2">
          <StudioIconButton icon={Download} label="Экспорт" />
        </div>
      </header>

      {/* Middle Workspace */}
      <div className="flex min-h-0 flex-1">
        {/* Left Tool Dock (48px) */}
        <nav className="flex w-12 shrink-0 flex-col items-center gap-2 border-r border-white/[0.08] bg-[#1C1C1E] py-2">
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
