import { StudioIconButton } from "@shared/ui";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Square, X } from "lucide-react";
import React, { useEffect, useState } from "react";

import logoUrl from "../../src-tauri/icons/32x32.png";

const appWindow = getCurrentWindow();

const dragRegionProps = {
  "data-tauri-drag-region": "",
} as const;

export const Titlebar: React.FC = () => {
  const [isMaximized, setIsMaximized] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);

  useEffect(() => {
    document.body.dataset.maximized = String(isMaximized);
    document.body.dataset.fullscreen = String(isFullscreen);
  }, [isMaximized, isFullscreen]);

  useEffect(() => {
    let disposed = false;
    const syncWindowState = () => {
      void appWindow.isMaximized().then((value) => {
        if (!disposed) setIsMaximized(value);
      });
      void appWindow.isFullscreen().then((value) => {
        if (!disposed) setIsFullscreen(value);
      });
    };
    syncWindowState();
    const unlistenPromise = appWindow.onResized(syncWindowState);

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "F11") return;
      event.preventDefault();
      void appWindow.isFullscreen().then((value) => {
        void appWindow.setFullscreen(!value);
      });
    };
    window.addEventListener("keydown", handleKeyDown);

    return () => {
      disposed = true;
      window.removeEventListener("keydown", handleKeyDown);
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  return (
    <div
      inert={isFullscreen}
      className={`relative z-30 shrink-0 overflow-hidden transition-all duration-200 ease-in-out motion-reduce:transition-none ${
        isFullscreen ? "h-0 px-0 pt-0 pointer-events-none" : "h-11 px-1 pt-1"
      }`}
    >
      <header
        className={`flex h-10 select-none items-center transition-[transform,opacity] duration-200 ease-in-out motion-reduce:transition-none ${
          isFullscreen ? "-translate-y-full opacity-0" : "translate-y-0 opacity-100"
        }`}
        {...dragRegionProps}
        onDoubleClick={(event) => {
          if ((event.target as HTMLElement).closest("button")) return;
          void appWindow.toggleMaximize();
        }}
      >
        <div className="flex shrink-0 items-center gap-2 px-2">
          <img src={logoUrl} alt="" className="h-4 w-4" draggable={false} />
          <span className="text-xs font-medium text-white/80">Apricot</span>
        </div>

        <div className="min-w-0 flex-1 self-stretch" {...dragRegionProps} />

        <div className="flex items-center gap-1 px-1">
          <StudioIconButton
            icon={Minus}
            label="Свернуть"
            variant="ghost"
            className="w-11 hover:bg-white/10 active:bg-white/10"
            onClick={() => {
              void appWindow.minimize();
            }}
          />
          <StudioIconButton
            icon={isMaximized ? Copy : Square}
            label={isMaximized ? "Восстановить" : "Развернуть"}
            variant="ghost"
            className="w-11 hover:bg-white/10 active:bg-white/10 [&>svg]:h-3 [&>svg]:w-3"
            onClick={() => {
              void appWindow.toggleMaximize();
            }}
          />
          <StudioIconButton
            icon={X}
            label="Закрыть"
            variant="ghost"
            className="w-11 hover:bg-[#B91C1C] hover:text-white active:bg-[#DC2626] active:text-white"
            onClick={() => {
              void appWindow.close();
            }}
          />
        </div>
      </header>
    </div>
  );
};
