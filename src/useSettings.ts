import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Settings, type SettingsView } from "./api";
import { followLanguage } from "./i18n";
import { attempt } from "./overlays";

/** Last known settings, so the first frame already has the right colours and start page. */
export function cachedSettings(): Partial<Settings> {
  try {
    return JSON.parse(localStorage.settings ?? "{}");
  } catch {
    return {};
  }
}

const darkSystem = matchMedia("(prefers-color-scheme: dark)");

function readableOn(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => (parseInt(hex.slice(i, i + 2), 16) / 255) ** 2.2);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.22 ? "#0c0e1a" : "#ffffff";
}

export function applyLook(s: Partial<Settings>) {
  const root = document.documentElement;
  const theme = s.theme ?? "dark";
  root.dataset.theme = theme === "system" ? (darkSystem.matches ? "dark" : "light") : theme;
  root.dataset.corners = s.corners ?? "normal";
  root.dataset.density = s.density ?? "normal";
  root.dataset.typeface = s.typeface ?? "standard";
  root.dataset.glow = s.glow === false ? "off" : "on";
  root.dataset.motion = s.motion === false ? "off" : "on";
  if (s.accent && /^#[0-9a-f]{6}$/i.test(s.accent)) {
    root.style.setProperty("--accent", s.accent);
    root.style.setProperty("--accent-text", readableOn(s.accent));
  }
  const canvas = getComputedStyle(root).getPropertyValue("--canvas").trim();
  if (/^#[0-9a-f]{6}$/i.test(canvas)) void api.paintFrame(canvas).catch(() => {});
}

/** For the small windows: their look, and the language of the main one. */
export function applyView(v: SettingsView) {
  applyLook(v.settings);
  followLanguage(v.interfaceLanguage);
}

export function useSettings() {
  const [view, setView] = useState<SettingsView | null>(null);
  const latest = useRef(view);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  /** Saves happen one after the other, or a quick second one would undo the first. */
  const queue = useRef<Promise<unknown>>(Promise.resolve());

  const show = useCallback((v: SettingsView) => {
    latest.current = v;
    followLanguage(v.interfaceLanguage);
    setView(v);
    localStorage.settings = JSON.stringify(v.settings);
  }, []);

  useEffect(() => {
    void attempt(api.settings()).then((v) => v && show(v));
    // Changed elsewhere, such as in another window: the language, for one, applies everywhere.
    const changed = listen<SettingsView>("settings-changed", (e) => show(e.payload));
    return () => void changed.then((off) => off());
  }, [show]);

  const s = view?.settings;
  useEffect(() => {
    if (!s) return;
    applyLook(s);
    const onSystem = () => applyLook(s);
    darkSystem.addEventListener("change", onSystem);
    return () => darkSystem.removeEventListener("change", onSystem);
  }, [s]);
  const zoom = s?.zoom;
  useEffect(() => {
    if (zoom) void getCurrentWebview().setZoom(zoom / 100);
  }, [zoom]);

  /** Saves at once; resolves with the result, or undefined if it was refused. */
  const save = useCallback(
    (change: Partial<Settings>): Promise<SettingsView | undefined> => {
      const run = queue.current.then(async () => {
        const now = latest.current;
        if (!now) return;
        clearTimeout(timer.current);
        const next = await attempt(api.saveSettings({ ...now.settings, ...change }));
        const result = next ?? (await attempt(api.settings()));
        if (result) show(result);
        return next;
      });
      queue.current = run.catch(() => {});
      return run;
    },
    [show],
  );

  /** For sliders and the like: visible at once, saved when the user pauses. */
  const adjust = useCallback(
    (change: Partial<Settings>) => {
      const now = latest.current;
      if (!now) return;
      show({ ...now, settings: { ...now.settings, ...change } });
      clearTimeout(timer.current);
      timer.current = setTimeout(() => void save({}), 300);
    },
    [save, show],
  );

  return { view, show, save, adjust };
}

export type SettingsHook = ReturnType<typeof useSettings>;
