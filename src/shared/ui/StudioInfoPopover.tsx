import "./studioInfoPopover.css";

import { DESIGN_TOKENS } from "@shared/tokens/designTokens";
import { Info } from "lucide-react";
import { type ReactNode, useId } from "react";

import { StudioIconButton } from "./StudioIconButton";

export function StudioInfoPopover({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();
  return (
    <>
      <StudioIconButton icon={Info} label={label} variant="ghost" popoverTarget={id} />
      <div
        id={id}
        popover="auto"
        role="note"
        aria-label={label}
        className="studio-info-popover rounded-xl border p-4 text-left text-xs leading-5 shadow-xl backdrop-blur-xl"
        style={{
          background: `color-mix(in srgb, ${DESIGN_TOKENS.colors.panel} 85%, transparent)`,
          borderColor: DESIGN_TOKENS.colors.divider,
          color: DESIGN_TOKENS.colors.textPrimary,
        }}
      >
        {children}
      </div>
    </>
  );
}
