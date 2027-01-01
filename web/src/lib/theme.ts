import { createSignal } from "solid-js";

export type Theme = "light" | "dark";

const THEME_KEY = "tumaa-theme";

function readSavedTheme(): Theme {
  try {
    const v = localStorage.getItem(THEME_KEY);
    if (v === "dark" || v === "light") return v;
  } catch {
    // Default to light.
  }
  return "light";
}

const [theme, setThemeSignal] = createSignal<Theme>("light");

export function applyTheme(next: Theme): void {
  const isDark = next === "dark";
  const root = document.documentElement;
  root.classList.toggle("dark", isDark);
  if (isDark) {
    root.setAttribute("data-theme", "dark");
  } else {
    root.removeAttribute("data-theme");
  }
  setThemeSignal(next);
  try {
    localStorage.setItem(THEME_KEY, next);
  } catch {
    // Ignore storage restrictions.
  }
}

export function initTheme(): Theme {
  const saved = readSavedTheme();
  applyTheme(saved);
  return saved;
}

export function toggleTheme(): void {
  applyTheme(theme() === "dark" ? "light" : "dark");
}

export { theme };
