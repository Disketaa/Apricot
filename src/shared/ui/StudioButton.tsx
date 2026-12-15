import React from "react";

interface StudioButtonProps {
  label: string;
  disabled?: boolean;
  onClick?: () => void;
}

export const StudioButton: React.FC<StudioButtonProps> = ({
  label,
  disabled = false,
  onClick,
}) => {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="flex h-8 w-full cursor-pointer items-center justify-center rounded-[8px] bg-[#0A84FF] px-3 text-[12px] font-medium text-white transition-opacity duration-150 hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-50"
    >
      {label}
    </button>
  );
};
