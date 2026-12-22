export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  disabled?: boolean;
}

interface StudioSegmentedControlProps<T extends string> {
  options: SegmentedOption<T>[];
  value: T;
  disabled?: boolean;
  onChange: (value: T) => void;
}

export function StudioSegmentedControl<T extends string>({
  options,
  value,
  disabled = false,
  onChange,
}: StudioSegmentedControlProps<T>) {
  return (
    <div
      className={`inline-flex h-7 items-center rounded-[8px] p-0.5 transition-colors duration-150 motion-reduce:transition-none ${
        disabled ? "bg-[#2C2C2E]/40" : "bg-[#2C2C2E]"
      }`}
    >
      {options.map((option) => {
        const isActive = option.value === value;
        const isDisabled = disabled || option.disabled;
        return (
          <button
            key={option.value}
            type="button"
            disabled={isDisabled}
            aria-pressed={isActive}
            onClick={() => onChange(option.value)}
            className={`h-6 rounded-[6px] px-2.5 text-[12px] font-medium transition-colors duration-150 motion-reduce:transition-none ${
              isDisabled
                ? "text-white/35"
                : isActive
                  ? "bg-[#3A3A3C] text-white"
                  : "text-white/60 hover:text-white/85"
            }`}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
