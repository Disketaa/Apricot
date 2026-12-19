import React from "react";

interface StudioSliderProps {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  defaultValue?: number;
  unit?: string;
  disabled?: boolean;
  onChange: (value: number) => void;
}

export const StudioSlider: React.FC<StudioSliderProps> = ({
  label,
  value,
  min,
  max,
  step = 1,
  defaultValue = 0,
  unit = "",
  disabled = false,
  onChange,
}) => {
  const percentage = Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100));

  const handleDoubleClick = () => {
    if (!disabled) onChange(defaultValue);
  };

  return (
    <div className="flex flex-col gap-1.5 py-1" onDoubleClick={handleDoubleClick}>
      <div className="flex items-center justify-between text-[12px] leading-4">
        <span className="text-white/80 font-medium">{label}</span>
        <span className="tabular-nums text-white/60">
          {value}
          {unit}
        </span>
      </div>
      <div className="relative flex h-4 items-center">
        <div className="h-[3px] w-full rounded-full bg-white/15 overflow-hidden">
          <div className="h-full bg-[#FB9F3A]" style={{ width: `${percentage}%` }} />
        </div>
        <input
          type="range"
          aria-label={label}
          min={min}
          max={max}
          step={step}
          value={value}
          disabled={disabled}
          onChange={(e) => onChange(Number(e.target.value))}
          className="peer absolute inset-0 h-full w-full cursor-pointer opacity-0"
        />
        <div
          className="pointer-events-none absolute h-3.5 w-3.5 -translate-x-1/2 rounded-full bg-white shadow-sm peer-focus-visible:ring-2 peer-focus-visible:ring-[#FB9F3A]"
          style={{ left: `${percentage}%` }}
        />
      </div>
    </div>
  );
};
