import { useEffect, useState } from "react";
import { api, type SettingsView } from "../api";
import { attempt } from "../overlays";
import { Icon } from "./Icon";
import type { View } from "./Sidebar";
import { pickAndImport } from "./Toolbar";

export function NoMatches({ onPictures }: { onPictures: () => void }) {
  const [missing, setMissing] = useState(false);
  useEffect(() => void api.picturesState().then((s) => setMissing(!s.ready)), []);
  return (
    <div className="empty">
      <Icon name="search" size={34} />
      <h2>No matches</h2>
      <p>Nothing similar was found either. Try other words, or remove a filter.</p>
      {missing && (
        <>
          <p>ScreenVault can also find pictures by what they show, such as “a red car” or “forest at night”.</p>
          <div className="buttons">
            <button onClick={onPictures}>Set up picture search</button>
          </div>
        </>
      )}
    </div>
  );
}

interface Props {
  view: View;
  settings: SettingsView | null;
  onSettings: (s: SettingsView) => void;
}

export function Empty({ view, settings, onSettings }: Props) {
  const [windowsFolder, setWindowsFolder] = useState<string | null>(null);
  useEffect(() => void api.screenshotsFolder().then(setWindowsFolder), []);

  if (view.page === "recent")
    return (
      <div className="empty">
        <Icon name="clock" size={34} />
        <h2>Nothing new</h2>
        <p>Screenshots added in the last 7 days appear here.</p>
      </div>
    );
  if (view.page === "favorites")
    return (
      <div className="empty">
        <Icon name="star" size={34} />
        <h2>No favorites yet</h2>
        <p>Open a screenshot and use the star, or press its shortcut, to keep it here.</p>
      </div>
    );
  if (view.page === "collection" || view.page === "tag")
    return (
      <div className="empty">
        <Icon name={view.page === "tag" ? "tag" : "folder"} size={34} />
        <h2>Nothing here yet</h2>
        <p>Select screenshots in your library, then choose “{view.page === "tag" ? "Add tag" : "Add to collection"}”.</p>
      </div>
    );

  const s = settings?.settings;
  const canWatch = s && windowsFolder && !s.watchedFolders.includes(windowsFolder);
  return (
    <div className="empty">
      <Icon name="image" size={34} />
      <h2>Your library is empty</h2>
      <p>
        {s?.captureShortcut || s?.printScreen ? (
          <>
            Press <kbd>{s.printScreen ? "Print Screen" : s.captureShortcut.replaceAll("+", " ")}</kbd> anywhere to capture,
          </>
        ) : (
          "Capture the screen,"
        )}{" "}
        drop images here, or import a folder. Text inside every image becomes searchable, and nothing leaves this device.
      </p>
      <div className="buttons">
        <button className="primary" onClick={() => pickAndImport(true)}>
          Import a folder…
        </button>
        {canWatch && (
          <button
            title={windowsFolder}
            onClick={async () => {
              const saved = await attempt(
                api.saveSettings({ ...s, watchedFolders: [...s.watchedFolders, windowsFolder] }),
              );
              if (saved) onSettings(saved);
            }}
          >
            Add my Windows screenshots and keep watching
          </button>
        )}
      </div>
    </div>
  );
}
