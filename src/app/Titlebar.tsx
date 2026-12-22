import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Square, X } from "lucide-react";
import React, { useEffect, useState } from "react";

import logoUrl from "../../src-tauri/icons/32x32.png";

const appWindow = getCurrentWindow();

const dragRegionProps = {
  "data-tauri-drag-region": "",
  onDoubleClick: () => {
    void appWindow.toggleMaximize();
  },
} as const;

const windowButtonClasses =
  "flex h-8 w-11 shrink-0 items-center justify-center rounded-lg text-white/60 transition-colors duration-150 hover:bg-white/10 hover:text-white focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/40 active:bg-white/10 active:text-white";

export const Titlebar: React.FC = () => {
  const [isMaximized, setIsMaximized] = useState(false);

  useEffect(() => {
    let disposed = false;
    void appWindow.isMaximized().then((value) => {
      if (!disposed) setIsMaximized(value);
    });
    const unlistenPromise = appWindow.onResized(() => {
      void appWindow.isMaximized().then((value) => {
        if (!disposed) setIsMaximized(value);
      });
    });

    return () => {
      disposed = true;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  const dragSide = (children: React.ReactNode, align: "start" | "end") => (
    <div className={`flex min-w-0 ${align === "end" ? "justify-end" : ""}`} {...dragRegionProps}>
      {children}
      <div className="min-w-0 flex-1" {...dragRegionProps} />
    </div>
  );

  return (
    <div className="relative z-30 shrink-0 px-2 pt-2">
      <header
        className="grid h-10 select-none grid-cols-[minmax(max-content,1fr)_auto_minmax(max-content,1fr)] items-center rounded-xl border border-white/[0.08] bg-[#1C1C1E]/45 backdrop-blur-2xl backdrop-saturate-180"
        {...dragRegionProps}
      >
        {dragSide(
          <div className="flex shrink-0 items-center gap-2 px-2">
            <img src={logoUrl} alt="" className="h-4 w-4" draggable={false} />
            <span className="text-xs font-medium text-white/80">Apricot</span>
          </div>,
          "start"
        )}

        <div className="flex items-center gap-1 px-1">
          <button
            type="button"
            aria-label="Свернуть"
            className={windowButtonClasses}
            onClick={() => {
              void appWindow.minimize();
            }}
          >
            <Minus size={16} strokeWidth={1.5} />
          </button>
          <button
            type="button"
            aria-label={isMaximized ? "Восстановить" : "Развернуть"}
            className={windowButtonClasses}
            onClick={() => {
              void appWindow.toggleMaximize();
            }}
          >
            {isMaximized ? (
              <Copy size={16} strokeWidth={1.5} />
            ) : (
              <Square size={16} strokeWidth={1.5} />
            )}
          </button>
          <button
            type="button"
            aria-label="Закрыть"
            className={`${windowButtonClasses} hover:bg-[#B91C1C] hover:text-white active:bg-[#DC2626]`}
            onClick={() => {
              void appWindow.close();
            }}
          >
            <X size={16} strokeWidth={1.5} />
          </button>
        </div>

        {dragSide(null, "end")}
      </header>
    </div>
  );
};
