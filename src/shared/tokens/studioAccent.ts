import type { CSSProperties } from "react";

export const STUDIO_ACCENTS = {
  neutral: "#C9CAD3",
  apricot: "#FB9F3A",
  rose: "#F198B3",
  lavender: "#BFA6F5",
  sky: "#8FC5F4",
  mint: "#8FD5BA",
} as const;

export type StudioAccent = keyof typeof STUDIO_ACCENTS;

export const studioAccentStyle = (accent: StudioAccent): CSSProperties =>
  ({ "--studio-accent": STUDIO_ACCENTS[accent] }) as CSSProperties;
