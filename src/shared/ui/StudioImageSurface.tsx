import React from "react";
export const StudioImageSurface: React.FC<{
  src: string;
  points: { x: number; y: number }[];
  disabled?: boolean;
  onPoint: (x: number, y: number) => void;
}> = ({ src, points, disabled, onPoint }) => (
  <button
    type="button"
    disabled={disabled}
    aria-label="Превью Meitu: нажмите для записи действия"
    onClick={(event) => {
      const rect = event.currentTarget.getBoundingClientRect();
      onPoint((event.clientX - rect.left) / rect.width, (event.clientY - rect.top) / rect.height);
    }}
    className="relative block w-full overflow-hidden rounded-lg bg-black disabled:opacity-60"
  >
    <img src={src} className="block w-full" draggable={false} alt="Окно Meitu" />
    {points.map((point, index) => (
      <span
        key={index}
        style={{ left: `${point.x * 100}%`, top: `${point.y * 100}%` }}
        className="pointer-events-none absolute flex h-5 w-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-[#0A84FF] text-[10px] text-white ring-1 ring-white tabular-nums"
      >
        {index + 1}
      </span>
    ))}
  </button>
);
