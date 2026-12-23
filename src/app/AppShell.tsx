import { Filmstrip } from "@features/filmstrip/Filmstrip";
import { PhotoSelectionSurface } from "@features/filmstrip/PhotoSelectionSurface";
import { Inspector } from "@features/inspector/Inspector";
import { CopyDiagnosticsAction } from "@features/project-macros/CopyDiagnosticsAction";
import { ProjectPicker } from "@features/projects/ProjectPicker";
import { uploadPhoto } from "@features/projects/uploadPhoto";
import { Viewport } from "@features/viewport/Viewport";
import { onMeituProgress, openProjectFolder } from "@shared/lib/tauri";
import { usePanelSize, useWindowSize } from "@shared/lib/usePanelSize";
import type { ViewMode } from "@shared/types";
import {
  type SegmentedOption,
  StudioButton,
  StudioIconButton,
  StudioResizeHandle,
  StudioScreenTransition,
  StudioSegmentedControl,
} from "@shared/ui";
import { ArrowLeft, ChevronLeft, ChevronUp, FolderOpen, Plus } from "lucide-react";
import React, { useEffect, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { Titlebar } from "./Titlebar";

const VIEW_MODE_OPTIONS: SegmentedOption<ViewMode>[] = [
  { value: "after", label: "После" },
  { value: "before", label: "До" },
  { value: "split", label: "Сравнение" },
];

export const AppShell: React.FC = () => {
  const windowSize = useWindowSize();
  const sidebar = usePanelSize(
    "apricot:sidebar-width",
    280,
    200,
    Math.min(640, windowSize.width - 320)
  );
  const gallery = usePanelSize(
    "apricot:gallery-height",
    132,
    132,
    Math.min(400, windowSize.height - 240),
    144
  );
  const [showProjects, setShowProjects] = useState(true);
  const [folderError, setFolderError] = useState("");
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
          target.isContentEditable ||
          target.getAttribute("role") === "separator")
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
    <PhotoSelectionSurface className="relative flex h-full w-full flex-col overflow-hidden bg-[#111113] text-white select-none">
      {/* Fullscreen Viewport behind translucent panels */}
      <div
        className="absolute inset-0 z-0 flex"
        style={
          {
            "--sidebar-width": `${sidebar.size}px`,
            "--gallery-height": `${gallery.size}px`,
            "--panel-transition-duration":
              sidebar.transitionDuration === "0ms" || gallery.transitionDuration === "0ms"
                ? "0ms"
                : "220ms",
          } as React.CSSProperties
        }
      >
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
          {folderError && (
            <span role="alert" className="truncate text-xs text-red-400" title={folderError}>
              {folderError}
            </span>
          )}
          <div className="shrink-0">
            <CopyDiagnosticsAction />
          </div>
          <div className="shrink-0">
            <StudioButton
              label="Открыть папку"
              icon={FolderOpen}
              variant="secondary"
              onClick={() => {
                setFolderError("");
                void openProjectFolder(project.id).catch((error) => setFolderError(String(error)));
              }}
            />
          </div>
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

      {/* Editor and gallery share the left column; the inspector spans both rows. */}
      <div className="pointer-events-none relative z-10 flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="min-h-0 flex-1" />
          <div
            className="relative shrink-0 transition-[height] motion-reduce:transition-none"
            style={{ height: gallery.size, transitionDuration: gallery.transitionDuration }}
          >
            <div
              inert={gallery.collapsed}
              className={`absolute inset-x-0 bottom-0 transition-transform motion-reduce:transition-none ${gallery.collapsed ? "translate-y-full pointer-events-none" : "pointer-events-auto"}`}
              style={{
                height: gallery.expandedSize,
                transitionDuration: gallery.transitionDuration,
              }}
            >
              <Filmstrip />
            </div>
            {gallery.collapsed ? (
              <div className="pointer-events-auto absolute bottom-2 left-1/2 z-20 -translate-x-1/2">
                <StudioIconButton
                  icon={ChevronUp}
                  label="Показать галерею"
                  onClick={gallery.expandToMinimum}
                />
              </div>
            ) : null}
            {(!gallery.collapsed || gallery.dragging) && (
              <div className="pointer-events-auto absolute inset-x-0 top-0 h-0">
                <StudioResizeHandle
                  label="Высота галереи"
                  orientation="horizontal"
                  value={gallery.size}
                  min={gallery.min}
                  max={gallery.max}
                  onChange={gallery.setSize}
                  onResizeMove={gallery.previewResize}
                  onDragStateChange={gallery.setDragging}
                  onResizeEnd={gallery.finishResize}
                  onCollapse={gallery.collapse}
                />
              </div>
            )}
          </div>
        </div>
        <div
          className="relative h-full shrink-0 transition-[width] motion-reduce:transition-none"
          style={{ width: sidebar.size, transitionDuration: sidebar.transitionDuration }}
        >
          <div
            inert={sidebar.collapsed}
            className={`absolute inset-y-0 right-0 flex transition-transform motion-reduce:transition-none ${sidebar.collapsed ? "translate-x-full pointer-events-none" : "pointer-events-auto"}`}
            style={{
              width: sidebar.expandedSize,
              transitionDuration: sidebar.transitionDuration,
            }}
          >
            <Inspector />
          </div>
          {sidebar.collapsed ? (
            <div className="pointer-events-auto absolute right-2 top-1/2 z-20 -translate-y-1/2">
              <StudioIconButton
                icon={ChevronLeft}
                label="Показать шаблоны"
                onClick={sidebar.expand}
              />
            </div>
          ) : null}
          {(!sidebar.collapsed || sidebar.dragging) && (
            <div className="pointer-events-auto absolute inset-y-0 left-0 w-0">
              <StudioResizeHandle
                label="Ширина панели шаблонов"
                orientation="vertical"
                value={sidebar.size}
                min={sidebar.min}
                max={sidebar.max}
                onChange={sidebar.setSize}
                onResizeMove={sidebar.previewResize}
                onDragStateChange={sidebar.setDragging}
                onResizeEnd={sidebar.finishResize}
                onCollapse={sidebar.collapse}
              />
            </div>
          )}
        </div>
      </div>
    </PhotoSelectionSurface>
  );

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#111113]">
      <Titlebar />
      <StudioScreenTransition
        screenKey={inProjectPicker ? "projects" : "editor"}
        className="min-h-0 flex-1"
      >
        {screen}
      </StudioScreenTransition>
    </div>
  );
};
