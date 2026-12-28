import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { api, type UpdateFound } from "../api";
import { sections } from "../whatsNew";
import { Icon } from "./Icon";

/** Kept while an update installs, to show what it brought once the new version has started. */
const KEPT = "updateNotes";

/**
 * Offers a newer version with what is new in it. It is looked for a moment after the window opens (see
 * update.rs for how often), and when the user asks under Settings. After the update, the new version shows
 * the same changes once more.
 */
export function Update({
  quiet,
  version,
  portable,
  onOpen,
}: {
  quiet: boolean;
  version: string | undefined;
  portable: boolean;
  onOpen: (open: boolean) => void;
}) {
  const [found, setFound] = useState<UpdateFound | null>(null);
  /** The update that was just installed. */
  const [installed, setInstalled] = useState<UpdateFound | null>(null);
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

  useEffect(() => {
    if (!version || !localStorage[KEPT]) return;
    try {
      const kept = JSON.parse(localStorage[KEPT]) as UpdateFound;
      if (kept.version === version) setInstalled(kept);
    } catch {
      // Not ours to show.
    }
    // Shown once. When the update did not happen, it is offered again anyway.
    localStorage.removeItem(KEPT);
  }, [version]);

  const shown = found ?? installed;
  const open = !!shown && !quiet;
  useEffect(() => onOpen(open), [open, onOpen]);
  if (!open || !shown) return null;

  const done = !found;
  const answer = (skip: boolean) => {
    setFound(null);
    void api.updateAnswer(skip);
  };
  const close = () => (done ? setInstalled(null) : answer(false));
  const install = async () => {
    if (!found) return;
    if (portable) {
      // There is no installer to run: the new zip replaces the program, and the Data folder stays.
      setProblem(null);
      try {
        await api.openProject("download");
      } catch (e) {
        setProblem(String(e));
      }
      return;
    }
    setProblem(null);
    setPercent(0);
    localStorage[KEPT] = JSON.stringify(found);
    try {
      await api.updateInstall(); // ScreenVault ends during this if it works
    } catch (e) {
      localStorage.removeItem(KEPT);
      setPercent(null);
      setProblem(String(e));
    }
  };
  return (
    <WhatsNew
      update={shown}
      done={done}
      portable={portable}
      percent={percent}
      problem={problem}
      onClose={close}
      onInstall={install}
      onSkip={() => answer(true)}
    />
  );
}

function WhatsNew({
  update,
  done,
  portable,
  percent,
  problem,
  onClose,
  onInstall,
  onSkip,
}: {
  update: UpdateFound;
  done: boolean;
  portable: boolean;
  percent: number | null;
  problem: string | null;
  onClose: () => void;
  onInstall: () => void;
  onSkip: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    // Not on a button: a key meant for something else must not start the update.
    (done ? dialog?.querySelector<HTMLElement>("footer .primary") : dialog)?.focus();
  }, [done]);
  const busy = percent !== null;
  const changes = sections(update.notes, update.version, update.current);
  const several = changes.length > 1;

  return (
    <dialog
      ref={ref}
      className="whatsnew"
      tabIndex={-1}
      aria-label={done ? `What is new in ScreenVault ${update.version}` : "A new version of ScreenVault"}
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onClose();
      }}
    >
      {!busy && (
        <button className="icon close" onClick={onClose} aria-label="Close" title="Close">
          <Icon name="close" size={15} />
        </button>
      )}
      <header>
        <span className="badge">
          <Icon name={done ? "sparkle" : "import"} size={20} />
        </span>
        <div>
          <h2>{done ? `You now have ScreenVault ${update.version}` : `ScreenVault ${update.version} is ready`}</h2>
          <p>
            {done
              ? "Here is what is new. Your screenshots and settings are as you left them."
              : `You have ${update.current}. Here is what changes. Your screenshots and settings stay as they are.`}
          </p>
        </div>
      </header>
      {/* Text from the internet, shown as text and nothing else. */}
      <div className="changes">
        {changes.length === 0 && <p>This version came without a list of changes.</p>}
        {changes.map((s) => (
          <section key={s.version}>
            {several && <h3>New in {s.version}</h3>}
            <ul>
              {s.changes.map((c, i) => (
                <li key={i} className={c.point ? undefined : "text"}>
                  {c.title && <b>{c.title}</b>}
                  <span>{c.text}</span>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
      {problem && <p className="bad">{problem}</p>}
      {portable && !done && (
        <p className="steps">
          In your browser, download <b translate="no">{`ScreenVault_${update.version}_x64-portable.zip`}</b>. Quit ScreenVault from its icon next to the clock, then unpack
          the zip into this same folder and replace the files. Your Data folder, with all your screenshots, stays as it is.
        </p>
      )}
      {done ? (
        <footer>
          <button className="primary" onClick={onClose}>
            Got it
          </button>
        </footer>
      ) : busy ? (
        <div className="downloading">
          <span>{percent < 100 ? `Downloading ${percent}%` : "Installing. ScreenVault will open again by itself."}</span>
          <progress value={percent} max={100} />
        </div>
      ) : (
        <footer>
          <button className="quiet" onClick={onSkip}>
            Skip this version
          </button>
          <span className="grow" />
          <button onClick={onClose}>Later</button>
          <button className="primary" onClick={onInstall}>
            {portable ? "Download it" : "Update now"}
          </button>
        </footer>
      )}
    </dialog>
  );
}
