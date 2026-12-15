export const DESIGN_TOKENS = {
  colors: {
    canvas: "#111113",
    panel: "#1C1C1E",
    control: "#2C2C2E",
    controlHover: "#3A3A3C",
    divider: "rgba(255, 255, 255, 0.08)",
    accent: "#0A84FF",
    textPrimary: "#FFFFFF",
    textSecondary: "rgba(255, 255, 255, 0.60)",
    textMuted: "rgba(255, 255, 255, 0.36)",
  },
  spacing: {
    unit: 4,
    panelPadding: 12,
    dockGap: 8,
  },
  typography: {
    fontFamily: '"Geologica", "Golos Text", -apple-system, BlinkMacSystemFont, sans-serif',
    fontFamilyParagraph: '"Golos Text", "Geologica", -apple-system, BlinkMacSystemFont, sans-serif',
  },
} as const;
