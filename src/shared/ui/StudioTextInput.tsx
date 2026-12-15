import React from "react";

export const StudioTextInput: React.FC<{
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  plain?: boolean;
  onEnter?: () => void;
  onEscape?: () => void;
  onBlur?: () => void;
}> = ({ value, onChange, placeholder, plain, onEnter, onEscape, onBlur }) => (
  <input
    autoFocus
    value={value}
    onChange={(event) => onChange(event.target.value)}
    onKeyDown={(event) => {
      if (event.key === "Enter") onEnter?.();
      if (event.key === "Escape") onEscape?.();
    }}
    onFocus={(event) => {
      if (plain) event.currentTarget.select();
    }}
    onBlur={onBlur}
    placeholder={placeholder}
    className={
      plain
        ? "block w-full bg-transparent text-sm font-medium text-white outline-none"
        : "h-8 w-full rounded-lg bg-[#111113] px-3 text-sm text-white outline-none ring-1 ring-white/15 focus:ring-[#0A84FF]"
    }
  />
);
