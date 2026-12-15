import React from "react";

export const StudioTextInput: React.FC<{
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  onEnter?: () => void;
}> = ({ value, onChange, placeholder, onEnter }) => (
  <input
    autoFocus
    value={value}
    onChange={(event) => onChange(event.target.value)}
    onKeyDown={(event) => {
      if (event.key === "Enter") onEnter?.();
    }}
    placeholder={placeholder}
    className="h-8 w-full rounded-lg bg-[#111113] px-3 text-sm text-white outline-none ring-1 ring-white/15 focus:ring-[#0A84FF]"
  />
);
