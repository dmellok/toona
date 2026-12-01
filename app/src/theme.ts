import { getCurrentWindow } from "@tauri-apps/api/window";

/** Light or dark, or whichever the system is in. */
export type Theme = "system" | "light" | "dark";

const KEY = "toona.theme";

export function storedTheme(): Theme {
  try {
    const value = localStorage.getItem(KEY);
    return value === "light" || value === "dark" ? value : "system";
  } catch {
    return "system";
  }
}

/** Paints the app in a theme, and has the window's title bar match it. */
export function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
  if ("__TAURI_INTERNALS__" in window) {
    // The title bar is the system's to draw; the app reads fine if it stays as it was.
    getCurrentWindow().setTheme(theme === "system" ? null : theme).catch(() => {});
  }
}

export function setTheme(theme: Theme) {
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // Storage is a convenience; the theme still holds until the window closes.
  }
  applyTheme(theme);
}
