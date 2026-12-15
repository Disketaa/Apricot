import { Filmstrip } from "@features/filmstrip/Filmstrip";
import { Inspector } from "@features/inspector/Inspector";
import { uploadAndProcessPhoto } from "@features/meitu/uploadPhoto";
import { Viewport } from "@features/viewport/Viewport";
import { ensureMeituLaunched, onMeituProgress } from "@shared/lib/tauri";
import type { ViewMode } from "@shared/types";
import { type SegmentedOption, StudioIconButton, StudioSegmentedControl } from "@shared/ui";
import { FolderOpen, Sparkles } from "lucide-react";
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
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const addLog = useEditorStore((state) => state.addLog);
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

  const activeIndex = photos.findIndex((p) => p.id === activePhotoId);
  const counterText =
    photos.length > 0 && activeIndex >= 0 ? `${activeIndex + 1} / ${photos.length}` : "0 / 0";

  return (
    <div className="relative flex h-screen w-screen flex-col overflow-hidden bg-[#111113] text-white select-none">
      {/* Fullscreen Viewport behind translucent panels */}
      <div className="absolute inset-0 z-0 flex">
        <Viewport />
      </div>

      {/* Top Toolbar (44px) */}
      <header className="relative z-10 flex h-11 w-full shrink-0 items-center justify-between border-b border-white/[0.12] bg-[#1C1C1E]/45 px-2 backdrop-blur-2xl backdrop-saturate-180">
        <div className="flex items-center gap-3">
          <StudioIconButton
            icon={FolderOpen}
            label="Загрузить фото"
            onClick={uploadAndProcessPhoto}
          />
          <span className="text-[12px] font-medium text-white/60 tabular-nums">{counterText}</span>
        </div>

        <StudioSegmentedControl
          options={VIEW_MODE_OPTIONS}
          value={viewMode}
          onChange={setViewMode}
        />

        <div className="w-8" />
      </header>

      {/* Middle Workspace */}
      <div className="pointer-events-none relative z-10 flex min-h-0 flex-1 justify-between">
        {/* Left Tool Dock (48px) */}
        <nav className="pointer-events-auto flex w-12 shrink-0 flex-col items-center gap-2 border-r border-white/[0.12] bg-[#1C1C1E]/45 py-2 backdrop-blur-2xl backdrop-saturate-180">
          <StudioIconButton
            icon={Sparkles}
            label="Meitu"
            active={activeToolId === "meitu"}
            onClick={() => setActiveToolId("meitu")}
          />
        </nav>

        {/* Right Inspector (280px) */}
        <div className="pointer-events-auto flex h-full">
          <Inspector />
        </div>
      </div>

      {/* Bottom Filmstrip (96px) */}
      <div className="relative z-10">
        <Filmstrip />
      </div>
    </div>
  );
};
