import React from "react";

interface StudioButtonProps {
  label: string;
  variant?: "primary" | "secondary";
  disabled?: boolean;
  onClick?: () => void;
}

export const StudioButton: React.FC<StudioButtonProps> = ({
  label,
  variant = "primary",
  disabled = false,
  onClick,
}) => {
  const variantClass =
    variant === "primary"
      ? "bg-[#0A84FF] text-white ring-1 ring-inset ring-white/20 hover:bg-[#1E8EFF]"
      : "bg-[#2C2C2E]/90 text-white/90 ring-1 ring-inset ring-white/[0.08] hover:bg-[#3A3A3C] hover:text-white";

  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={`flex h-8 w-full cursor-pointer items-center justify-center rounded-[8px] px-3 text-[12px] font-medium backdrop-blur-md transition-all duration-150 active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-45 disabled:active:scale-100 ${variantClass}`}
    >
      {label}
    </button>
  );
};
