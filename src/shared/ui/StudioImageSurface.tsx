import React from "react";

import { StudioLoadingGradient } from "./StudioLoadingGradient";

export const StudioImageSurface: React.FC<{
  src: string;
  points: { x: number; y: number }[];
  disabled?: boolean;
  loading?: boolean;
  onPoint: (x: number, y: number) => void;
}> = ({ src, points, disabled, loading, onPoint }) => (
  <button
    type="button"
    disabled={disabled}
    aria-label="Превью Meitu: нажмите для записи действия"
    aria-busy={loading || undefined}
    onClick={(event) => {
      const rect = event.currentTarget.getBoundingClientRect();
      onPoint((event.clientX - rect.left) / rect.width, (event.clientY - rect.top) / rect.height);
    }}
    className="relative mx-auto block max-h-[560px] w-fit max-w-full overflow-hidden rounded-lg bg-black disabled:opacity-60"
  >
    <img
      src={src}
      className={`block h-auto max-h-[560px] w-auto max-w-full transition-[filter] duration-300 ${
        loading ? "blur-sm brightness-75" : "blur-0"
      }`}
      draggable={false}
      alt="Окно Meitu"
    />
    {points.map((point, index) => (
      <span
        key={index}
        style={{ left: `${point.x * 100}%`, top: `${point.y * 100}%` }}
        className="pointer-events-none absolute flex h-5 w-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-[#0A84FF] text-[10px] text-white ring-1 ring-white tabular-nums"
      >
        {index + 1}
      </span>
    ))}
    {loading && <StudioLoadingGradient />}
  </button>
);
