import React from "react";

/** Animated shimmer band shown while an image/surface is (re)loading. */
export const StudioLoadingGradient: React.FC<{
  bandClassName?: string;
}> = ({ bandClassName = "w-[140%] via-white/[0.22]" }) => (
  <div className="pointer-events-none absolute inset-0 overflow-hidden" aria-hidden="true">
    <div
      className={`animate-shimmer-pingpong absolute inset-y-0 bg-gradient-to-r from-transparent to-transparent ${bandClassName}`}
    />
  </div>
);
