// Turns the appearance settings into CSS custom properties on <html>. Only values change, so a new
// look costs one style recalculation and nothing while the app runs (no blur, no animated effects).
import type { ColorKey, Corners, Settings, ThemeColors } from "./api";

type Appearance = Settings["appearance"];

/** The built-in colours, the same as in styles.css. */
export const THEME_COLORS: Record<"dark" | "light", Record<ColorKey, string>> = {
  dark: {
    background: "#0e1013",
    sidebar: "#121418",
    panel: "#171a1f",
    border: "#2a2f37",
    text: "#e8eaed",
    text_secondary: "#a3a9b3",
  },
  light: {
    background: "#f4f5f7",
    sidebar: "#eceef1",
    panel: "#ffffff",
    border: "#dcdfe4",
    text: "#16181c",
    text_secondary: "#4e5560",
  },
};

export const COLOR_LABELS: Record<ColorKey, string> = {
  background: "Background",
  sidebar: "Sidebar",
  panel: "Panels",
  border: "Borders",
  text: "Text",
  text_secondary: "Secondary text",
};

const RADII: Record<Corners, [number, number, number]> = {
  square: [2, 3, 4],
  normal: [6, 8, 12],
  round: [10, 14, 20],
};

const HEX = /^#[0-9a-fA-F]{6}$/;

function rgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** `a` moved `t` (0–1) of the way towards `b`. */
export function mix(a: string, b: string, t: number): string {
  const [x, y] = [rgb(a), rgb(b)];
  return "#" + x.map((v, i) => Math.round(v + (y[i]! - v) * t).toString(16).padStart(2, "0")).join("");
}

function luminance(hex: string): number {
  const lin = (v: number) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  const [r, g, b] = rgb(hex).map(lin) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio, 1–21. Body text wants at least 4.5. */
export function contrast(a: string, b: string): number {
  const [l1, l2] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (l1 + 0.05) / (l2 + 0.05);
}

export function contrastText(hex: string): string {
  return contrast(hex, "#111111") > contrast(hex, "#ffffff") ? "#111" : "#fff";
}

/** The colours in use: own ones where set, the theme's otherwise. */
export function effectiveColors(own: ThemeColors, dark: boolean): Record<ColorKey, string> {
  const base = THEME_COLORS[dark ? "dark" : "light"];
  const out = { ...base };
  for (const k of Object.keys(base) as ColorKey[]) {
    const v = own[k];
    if (v && HEX.test(v)) out[k] = v;
  }
  return out;
}

const OWN_VARS = ["--bg", "--bg-sidebar", "--surface", "--surface-2", "--surface-3", "--border", "--text", "--text-2", "--text-3"];

export function applyAppearance(root: HTMLElement, a: Appearance, dark: boolean): void {
  root.dataset.theme = dark ? "dark" : "light";
  root.dataset.density = a.density;
  root.dataset.reduceMotion = String(a.reduce_motion);
  const st = root.style;
  if (HEX.test(a.accent)) {
    st.setProperty("--accent", a.accent);
    st.setProperty("--accent-contrast", contrastText(a.accent));
  }

  const own = dark ? a.colors_dark : a.colors_light;
  if (Object.values(own).some((v) => v)) {
    const c = effectiveColors(own, dark);
    // The in-between shades follow the chosen panel and text colours.
    const vars: Record<string, string> = {
      "--bg": c.background,
      "--bg-sidebar": c.sidebar,
      "--surface": c.panel,
      "--surface-2": mix(c.panel, c.text, 0.05),
      "--surface-3": mix(c.panel, c.text, 0.1),
      "--border": c.border,
      "--text": c.text,
      "--text-2": c.text_secondary,
      "--text-3": mix(c.text_secondary, c.background, 0.35),
    };
    for (const [k, v] of Object.entries(vars)) st.setProperty(k, v);
  } else {
    // Back to the theme's own values from styles.css.
    for (const k of OWN_VARS) st.removeProperty(k);
  }

  const [s, m, l] = RADII[a.corners] ?? RADII.normal;
  st.setProperty("--radius-s", `${s}px`);
  st.setProperty("--radius-m", `${m}px`);
  st.setProperty("--radius-l", `${l}px`);
  st.setProperty("--text-scale", String((a.text_scale || 100) / 100));
  if (a.font) st.setProperty("--font", `"${a.font.replace(/["\\]/g, "")}", ${DEFAULT_FONT}`);
  else st.removeProperty("--font");
}

const DEFAULT_FONT = `"Segoe UI Variable Text", "Segoe UI", system-ui, -apple-system, "Inter", "Cantarell", "Noto Sans", sans-serif`;

/** Fonts that come with the system. A font that is not installed falls back to the normal one. */
export function fontChoices(linux: boolean): string[] {
  return linux
    ? ["Ubuntu", "Noto Sans", "DejaVu Sans", "Cantarell", "Liberation Sans", "Noto Serif", "DejaVu Sans Mono"]
    : ["Segoe UI", "Arial", "Bahnschrift", "Calibri", "Verdana", "Tahoma", "Trebuchet MS", "Georgia", "Consolas", "Cascadia Code", "Comic Sans MS"];
}

/** `known` in the stored order; ids missing from it follow in their default order, unknown ids are left out. */
export function ordered(order: string[], known: readonly string[]): string[] {
  const out = order.filter((id, i) => known.includes(id) && order.indexOf(id) === i);
  for (const id of known) if (!out.includes(id)) out.push(id);
  return out;
}

export const HOME_SECTIONS = ["capture", "recent", "storage", "library"] as const;
export const HOME_LABELS: Record<(typeof HOME_SECTIONS)[number], string> = {
  capture: "Capture",
  recent: "Recent clips",
  storage: "Storage",
  library: "Library",
};
export const SIDEBAR_PAGES = ["home", "clips", "screenshots", "recording", "games", "settings"] as const;
