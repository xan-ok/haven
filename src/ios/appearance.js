import { buildTokens, createThemeOverrides, cssVariables } from "../theme/tokens.js";

const colors = {
  primary: "#8FE0B5",
  background: "#101114",
  surface: "#1B1D22",
  text: "#F2F3F5",
  textMuted: "#AEB3BC",
  border: "#323640",
  success: "#8FE0B5",
  warning: "#F1CF8D",
  danger: "#FF8D91",
};

const tokens = {
  ...buildTokens({ colors, radius: { small: 8, medium: 12, large: 20 } }),
  bgTop: colors.background,
  bgBottom: colors.background,
  surfaceSolid: colors.surface,
};

export const iosThemeOverrides = createThemeOverrides(tokens);
export const iosThemeCss = {
  ...cssVariables(tokens),
  "--ios-background": colors.background,
  "--ios-surface": colors.surface,
  "--ios-text": colors.text,
  "--ios-muted": colors.textMuted,
  "--ios-accent": colors.primary,
  "--ios-line": colors.border,
  colorScheme: "dark",
};
