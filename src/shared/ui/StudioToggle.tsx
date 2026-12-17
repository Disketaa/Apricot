import React from "react";

interface StudioToggleProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}

export const StudioToggle: React.FC<StudioToggleProps> = ({ label, checked, onChange }) => {
  return (
    <div className="flex items-center justify-between py-1">
      <span className="text-[12px] font-medium text-white/80">{label}</span>
      <button
        type="button"
        role="switch"
        aria-label={label}
        aria-checked={checked}
        onClick={() => onChange(!checked)}
        className={`relative inline-flex h-[22px] w-[38px] shrink-0 cursor-pointer items-center rounded-full transition-colors duration-150 ${
          checked ? "bg-[#FB9F3A]" : "bg-[#2C2C2E]"
        }`}
      >
        <span
          className={`inline-block h-[18px] w-[18px] rounded-full bg-white transition-transform duration-150 ${
            checked ? "translate-x-[18px]" : "translate-x-[2px]"
          }`}
        />
      </button>
    </div>
  );
};
