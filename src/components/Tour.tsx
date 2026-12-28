import { listen } from "@tauri-apps/api/event";
import { type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import { attempt } from "../overlays";
import type { SettingsHook } from "../useSettings";
import { Icon, type IconName } from "./Icon";

type Step = "welcome" | "key" | "try" | "find" | "more" | "tray";

/** Part of the window each step points at. */
const TARGETS: Partial<Record<Step, string>> = { find: ".toolbar .search", more: ".toolbar .split" };

/**
 * Shows someone who has never used a screenshot program how to take one, find it again and what else
 * there is. One thought at a time, in everyday words. It can be left at any point.
 */
export function Tour({ hook, onClose }: { hook: SettingsHook; onClose: () => void }) {
  const s = hook.view!.settings;
  // Someone who has chosen already is not asked again.
  const [steps] = useState<Step[]>(() =>
    (["welcome", "key", "try", "find", "more", "tray"] as Step[]).filter((x) => x !== "key" || !s.printScreen),
  );
  const [at, setAt] = useState(0);
  const [taken, setTaken] = useState(false);
  // The portable copy may be on a drive that is not always there: it only starts with Windows if asked.
  const [autostart, setAutostart] = useState(!hook.view?.portable);
  const [busy, setBusy] = useState(false);
  const step = steps[at];
  const dialog = useRef<HTMLDialogElement>(null);
  const next = useRef<HTMLButtonElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  useEffect(() => next.current?.focus(), [step, taken]);
  useEffect(() => {
    const off = listen("captured", () => setTaken(true));
    return () => void off.then((f) => f());
  }, []);

  const close = useCallback(() => {
    void hook.save({ tourDone: true, askedPrintScreen: true });
    onClose();
  }, [hook, onClose]);
  const forward = () => (at + 1 < steps.length ? setAt(at + 1) : close());

  const useKey = async () => {
    setBusy(true);
    const saved = await hook.save({ askedPrintScreen: true, printScreen: true, captureTool: "screenVault" });
    if (saved && autostart && !saved.launchAtLogin) {
      const view = await attempt(api.setLaunchAtLogin(true));
      if (view) hook.show(view);
    }
    setBusy(false);
    forward(); // if the key could not be had, a message has said so, and the usual shortcut is shown
  };

  const key = s.printScreen ? "Print Screen" : s.captureShortcut.replaceAll("+", " + ");
  const button = (text: string, run: () => void) => (
    <button ref={next} className="primary big" disabled={busy} onClick={run}>
      {text}
    </button>
  );

  const content: Record<Step, { title: string; body: ReactNode; picture?: ReactNode; buttons: ReactNode }> = {
    welcome: {
      title: "Welcome to ScreenVault",
      picture: <Cards />,
      body: (
        <>
          <p>A screenshot is a photo of your screen. ScreenVault takes them, keeps them all in one place, and helps you find them again later.</p>
          <p>This short tour shows you how. It takes about one minute.</p>
        </>
      ),
      buttons: button("Show me", forward),
    },
    key: {
      title: "One key for every screenshot",
      picture: <Keyboard />,
      body: (
        <>
          <p>
            Your keyboard has a key called <b>Print Screen</b>. It is at the top right and may say <b>PrtSc</b> or <b>Impr écran</b>.
          </p>
          <p>Should this key open ScreenVault? You can change your mind later in Settings.</p>
          {!hook.view!.launchAtLogin && (
            <label className="check">
              <input type="checkbox" checked={autostart} onChange={(e) => setAutostart(e.target.checked)} />
              <span>
                Start ScreenVault when I turn on my computer
                <small>So the key always works. It waits quietly and uses almost no memory.</small>
              </span>
            </label>
          )}
        </>
      ),
      buttons: (
        <>
          <button className="big" disabled={busy} onClick={forward}>
            No, leave it
          </button>
          {button("Yes, use this key", () => void useKey())}
        </>
      ),
    },
    try: taken
      ? {
          title: "Well done, that is all there is to it",
          picture: (
            <span className="tour-done">
              <Icon name="check" size={44} />
            </span>
          ),
          body: <p>Your screenshot is saved. It is also copied, so you can paste it into a message or an e-mail with Ctrl + V.</p>,
          buttons: button("Next", forward),
        }
      : {
          title: "Take your first screenshot",
          picture: <Drag />,
          body: (
            <ol>
              <li>
                Press {key ? <kbd>{key}</kbd> : "the Capture button"}. The screen stands still for a moment. That is normal.
              </li>
              <li>Hold the left mouse button and drag over the part you want.</li>
              <li>Let go. Done.</li>
            </ol>
          ),
          buttons: (
            <>
              <button className="big" onClick={forward}>
                Later
              </button>
              {button("Try it now", () => void attempt(api.capture()))}
            </>
          ),
        },
    find: {
      title: "Find it again",
      body: (
        <>
          <p>
            Type any word you remember <b>from inside the picture</b>: a name, a price, a title. ScreenVault reads the text in
            your screenshots for you.
          </p>
          <p>Small typing mistakes are fine.</p>
        </>
      ),
      buttons: button("Next", forward),
    },
    more: {
      title: "There is more when you need it",
      body: (
        <ul className="tour-list">
          <More icon="edit" name="Draw or blur">
            Point at something with an arrow, or hide private parts.
          </More>
          <More icon="video" name="Record">
            Make a video or GIF of what happens on the screen.
          </More>
          <More icon="scroll" name="Scrolling page">
            Save a long page as one picture.
          </More>
          <More icon="text" name="Copy text">
            Copy words out of a picture.
          </More>
        </ul>
      ),
      buttons: button("Next", forward),
    },
    tray: {
      title: "Good to know",
      picture: <Tray />,
      body: (
        <>
          <p>
            When you close this window, ScreenVault <b>keeps waiting</b> next to the clock. Click its icon to open it again. To
            quit, right-click the icon.
          </p>
          <p>
            Your pictures <b>stay on this computer</b>. Nothing is uploaded, and there is no account.
          </p>
        </>
      ),
      buttons: button("Start using ScreenVault", close),
    },
  };
  const { title, body, picture, buttons } = content[step];
  const hole = useTarget(TARGETS[step], step);

  return (
    <dialog
      ref={dialog}
      className={hole ? "tour pointing" : "tour"}
      aria-label="Welcome tour"
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      {hole && <div className="hole" style={{ left: hole.x, top: hole.y, width: hole.w, height: hole.h }} />}
      <div
        className="tour-card"
        key={step + taken}
        style={hole ? { position: "absolute", top: hole.y + hole.h + 18, left: hole.left } : undefined}
      >
        {at + 1 < steps.length && (
          <button className="quiet skip" onClick={close}>
            Skip the tour
          </button>
        )}
        {picture && <div className="tour-picture">{picture}</div>}
        <h2>{title}</h2>
        <div className="tour-text">{body}</div>
        <footer>
          <span className="tour-dots" role="img" aria-label={`Step ${at + 1} of ${steps.length}`}>
            {steps.map((x, i) => (
              <i key={x} className={i === at ? "on" : undefined} />
            ))}
          </span>
          <span className="spacer" />
          {buttons}
        </footer>
      </div>
    </dialog>
  );
}

const CARD = 460;

/** Where on the window the target is, and where the card below it starts. */
function useTarget(selector: string | undefined, step: string) {
  const [place, setPlace] = useState<{ x: number; y: number; w: number; h: number; left: number } | null>(null);
  useLayoutEffect(() => {
    const measure = () => {
      const r = selector && document.querySelector(selector)?.getBoundingClientRect();
      if (!r) return setPlace(null);
      const left = Math.max(12, Math.min(innerWidth - CARD - 12, r.x + r.width / 2 - CARD / 2));
      setPlace({ x: r.x - 8, y: r.y - 8, w: r.width + 16, h: r.height + 16, left });
    };
    measure();
    addEventListener("resize", measure);
    return () => removeEventListener("resize", measure);
  }, [selector, step]);
  return place;
}

const More = ({ icon, name, children }: { icon: IconName; name: string; children: ReactNode }) => (
  <li>
    <Icon name={icon} size={20} />
    <span>
      <b>{name}</b>
      {children}
    </span>
  </li>
);

// ---------------------------------------------------------------- pictures

const Cards = () => (
  <svg viewBox="0 0 260 120" className="art">
    <g className="fan a">
      <rect x="62" y="26" width="84" height="62" rx="7" />
      <path d="M74 44h44M74 56h58M74 68h30" />
    </g>
    <g className="fan b">
      <rect x="114" y="26" width="84" height="62" rx="7" />
      <path d="M126 76l18-22 13 14 9-9 20 17z" />
    </g>
    <g className="fan c">
      <rect x="88" y="16" width="84" height="78" rx="7" />
      <circle cx="126" cy="50" r="14" />
      <path d="M136 61l14 15" />
    </g>
  </svg>
);

const Keyboard = () => (
  <svg viewBox="0 0 260 96" className="art">
    {Array.from({ length: 10 }, (_, i) => (
      <rect key={i} x={10 + i * 19} y="12" width="15" height="13" rx="3" />
    ))}
    {Array.from({ length: 24 }, (_, i) => (
      <rect key={`k${i}`} x={10 + (i % 8) * 23.6} y={33 + Math.floor(i / 8) * 19} width="19.600" height="15" rx="3" />
    ))}
    {[0, 1, 2].map((i) => (
      <rect key={`n${i}`} x={208 + i * 16} y="52" width="12" height="15" rx="3" />
    ))}
    <g className="key">
      <rect x="204" y="8" width="48" height="26" rx="5" />
      <text x="228" y="25" textAnchor="middle">
        PrtSc
      </text>
    </g>
  </svg>
);

const Drag = () => (
  <svg viewBox="0 0 260 120" className="art drag">
    <rect x="30" y="8" width="200" height="104" rx="8" />
    <path d="M44 26h60M44 38h96M44 90h120M44 100h74" />
    <rect className="area" x="70" y="30" width="118" height="60" />
    <path className="pointer" d="M0 0l0 17 4.500-4 3 7 3-1.300-3-6.800 6-.500z" />
  </svg>
);

const Tray = () => (
  <svg viewBox="0 0 260 70" className="art">
    <rect x="6" y="18" width="248" height="36" rx="6" />
    <path d="M150 36l5-5 5 5M199 31h32M199 41h24" />
    <g className="key">
      <rect x="167" y="25" width="22" height="22" rx="5" />
    </g>
    <circle className="ring" cx="178" cy="36" r="18" />
  </svg>
);
