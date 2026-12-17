import { Filmstrip } from "@features/filmstrip/Filmstrip";
import { PhotoSelectionSurface } from "@features/filmstrip/PhotoSelectionSurface";
import { Inspector } from "@features/inspector/Inspector";
import { ProjectPicker } from "@features/projects/ProjectPicker";
import { uploadPhoto } from "@features/projects/uploadPhoto";
import { Viewport } from "@features/viewport/Viewport";
import { onMeituProgress } from "@shared/lib/tauri";
import type { ViewMode } from "@shared/types";
import {
  type SegmentedOption,
  StudioButton,
  StudioIconButton,
  StudioScreenTransition,
  StudioSegmentedControl,
} from "@shared/ui";
import { ArrowLeft, Plus } from "lucide-react";
import React, { useEffect, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const VIEW_MODE_OPTIONS: SegmentedOption<ViewMode>[] = [
  { value: "after", label: "После" },
  { value: "before", label: "До" },
  { value: "split", label: "Сравнение" },
];

export const AppShell: React.FC = () => {
  const [showProjects, setShowProjects] = useState(true);
  const project = useEditorStore((state) => state.project);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const viewMode = useEditorStore((state) => state.viewMode);
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const selectNextPhoto = useEditorStore((state) => state.selectNextPhoto);
  const selectPrevPhoto = useEditorStore((state) => state.selectPrevPhoto);
  const setProgress = useEditorStore((state) => state.setProgress);
  const inProjectPicker = showProjects || !project;
  const toolbarDisabled = isProcessing || isUpdatingPhotos;

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (inProjectPicker || e.ctrlKey || e.metaKey || e.altKey) return;
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }

      if (e.code === "ArrowLeft" || e.code === "KeyA") {
        e.preventDefault();
        selectPrevPhoto();
      } else if (e.code === "ArrowRight" || e.code === "KeyD") {
        e.preventDefault();
        selectNextPhoto();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [inProjectPicker, selectNextPhoto, selectPrevPhoto]);

  useEffect(() => {
    const unlistenPromise = onMeituProgress((progress) => {
      setProgress(progress);
    });

    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [setProgress]);

  const activeIndex = photos.findIndex((p) => p.id === activePhotoId);
  const canCompare = Boolean(photos[activeIndex]?.processedPath);
  const screen = inProjectPicker ? (
    <ProjectPicker onClose={() => setShowProjects(false)} />
  ) : (
    <PhotoSelectionSurface className="relative flex h-screen w-screen flex-col overflow-hidden bg-[#111113] text-white select-none">
      {/* Fullscreen Viewport behind translucent panels */}
      <div className="absolute inset-0 z-0 flex">
        <Viewport />
      </div>

      {/* Top Toolbar (44px) */}
      <header className="relative z-10 grid h-11 w-full shrink-0 grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-4 border-b border-white/[0.12] bg-[#1C1C1E]/45 px-3 backdrop-blur-2xl backdrop-saturate-180">
        <div className="flex min-w-0 items-center gap-3">
          <div className="shrink-0">
            <StudioIconButton
              icon={ArrowLeft}
              label="Назад к проектам"
              variant="ghost"
              disabled={toolbarDisabled}
              onClick={() => setShowProjects(true)}
            />
          </div>
          <span className="min-w-0 truncate text-xs font-medium text-white/80" title={project.name}>
            {project.name}
          </span>
        </div>

        <StudioSegmentedControl
          options={VIEW_MODE_OPTIONS}
          value={viewMode}
          disabled={!canCompare}
          onChange={setViewMode}
        />

        <div className="flex min-w-0 items-center justify-end gap-3">
          {activeIndex >= 0 && (
            <span className="shrink-0 text-xs font-medium whitespace-nowrap text-white/60 tabular-nums">
              {activeIndex + 1} / {photos.length}
            </span>
          )}
          <div className="shrink-0">
            <StudioButton
              label="Добавить фото"
              icon={Plus}
              variant="secondary"
              accent="apricot"
              disabled={toolbarDisabled}
              onClick={uploadPhoto}
            />
          </div>
        </div>
      </header>

      {/* Middle Workspace */}
      <div className="pointer-events-none relative z-10 flex min-h-0 flex-1 justify-end">
        {/* Right Inspector (280px) */}
        <div className="pointer-events-auto flex h-full">
          <Inspector />
        </div>
      </div>

      {/* Bottom Filmstrip (96px) */}
      <div className="relative z-10">
        <Filmstrip />
      </div>
    </PhotoSelectionSurface>
  );

  return (
    <StudioScreenTransition screenKey={inProjectPicker ? "projects" : "editor"}>
      {screen}
    </StudioScreenTransition>
  );
};
