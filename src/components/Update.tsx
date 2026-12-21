import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api, type UpdateFound } from "../api";
import { Icon } from "./Icon";

/**
 * Offers a newer version, in the corner and without blocking anything. It is looked for a moment after
 * the window opens (see update.rs for how often), and when the user asks under Settings.
 */
export function Update({ quiet, onOpen }: { quiet: boolean; onOpen: (open: boolean) => void }) {
  const [found, setFound] = useState<UpdateFound | null>(null);
  /** Percent downloaded, once the user has said yes. */
  const [percent, setPercent] = useState<number | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    const t = setTimeout(() => void api.updateCheck(false).then(setFound, () => {}), 2_500);
    const subscriptions = [
      listen<UpdateFound>("update-found", (e) => setFound(e.payload)),
      listen<number>("update-progress", (e) => setPercent(e.payload)),
    ];
    return () => {
      clearTimeout(t);
      subscriptions.forEach((s) => void s.then((off) => off()));
    };
  }, []);
  const open = !!found && !quiet;
  useEffect(() => onOpen(open), [open, onOpen]);
  if (!open || !found) return null;

  const answer = (skip: boolean) => {
    setFound(null);
    void api.updateAnswer(skip);
  };
  const install = async () => {
    setProblem(null);
    setPercent(0);
    try {
      await api.updateInstall(); // ScreenVault ends during this if it works
    } catch (e) {
      setPercent(null);
      setProblem(String(e));
    }
  };
  const busy = percent !== null;
  return (
    <div className="thanks update" role="dialog" aria-label="A new version of ScreenVault">
      {!busy && (
        <button className="icon" onClick={() => answer(false)} aria-label="Close" title="Close">
          <Icon name="close" size={15} />
        </button>
      )}
      <h2>
        <Icon name="import" size={20} />
        ScreenVault {found.version} is ready
      </h2>
      <p>You have {found.current}. Your screenshots and settings stay as they are.</p>
      {/* Text from the internet, shown as text and nothing else. */}
      {found.notes && !busy && <div className="notes">{found.notes}</div>}
      {problem && <p className="bad">{problem}</p>}
      {busy ? (
        <div className="downloading">
          <span>{percent < 100 ? `Downloading ${percent}%` : "Installing. ScreenVault will open again by itself."}</span>
          <progress value={percent} max={100} />
        </div>
      ) : (
        <div className="buttons start">
          <button className="primary" onClick={install}>
            Update now
          </button>
          <button onClick={() => answer(false)}>Later</button>
          <button className="quiet" onClick={() => answer(true)}>
            Skip this version
          </button>
        </div>
      )}
    </div>
  );
}
