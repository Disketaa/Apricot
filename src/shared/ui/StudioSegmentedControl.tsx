export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

interface StudioSegmentedControlProps<T extends string> {
  options: SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
}

export function StudioSegmentedControl<T extends string>({
  options,
  value,
  onChange,
}: StudioSegmentedControlProps<T>) {
  return (
    <div className="inline-flex h-7 items-center rounded-[8px] bg-[#2C2C2E] p-0.5">
      {options.map((option) => {
        const isActive = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            onClick={() => onChange(option.value)}
            className={`h-6 rounded-[6px] px-2.5 text-[12px] font-medium transition-colors duration-150 ${
              isActive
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
