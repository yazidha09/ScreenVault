import { listen } from "@tauri-apps/api/event";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { api, type PhoneSession } from "../api";
import { plural } from "../format";
import { toast } from "../overlays";
import { Icon } from "./Icon";

/** The QR code, drawn square by square with a white border, as cameras need it. */
function Qr({ size, code }: { size: number; code: string }) {
  const margin = 4;
  let path = "";
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) if (code[y * size + x] === "1") path += `M${x + margin} ${y + margin}h1v1h-1z`;
  const side = size + 2 * margin;
  return (
    <svg className="qr" viewBox={`0 0 ${side} ${side}`} shapeRendering="crispEdges" role="img" aria-label="QR code">
      <rect width={side} height={side} fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
  );
}

/** One step of the guide: its number, or a tick once it has happened. */
function Step({ n, done, title, children }: { n: number; done: boolean; title: string; children?: ReactNode }) {
  return (
    <li className={done ? "done" : undefined}>
      <span className="n">{done ? <Icon name="check" size={14} /> : n}</span>
      <div>
        <b>{title}</b>
        {children && <small>{children}</small>}
      </div>
    </li>
  );
}

/**
 * Screenshots from a phone, over the home network: the phone scans the code and sends pictures from its
 * browser. The page exists while this window is open. The steps tick themselves off as they happen.
 */
export function PhoneDialog({ onClose }: { onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const [session, setSession] = useState<PhoneSession | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [connected, setConnected] = useState(false);
  const [received, setReceived] = useState<string[]>([]);

  useEffect(() => {
    ref.current?.showModal();
    api.phoneStart().then(setSession, (e) => setProblem(String(e)));
    const subscriptions = [
      listen("phone-opened", () => setConnected(true)),
      listen<string>("phone-received", (e) => {
        setConnected(true);
        setReceived((r) => [e.payload, ...r]);
      }),
      listen("phone-stopped", () => {
        toast("The page for the phone closed after 15 minutes without use");
        close.current();
      }),
    ];
    return () => {
      void api.phoneStop();
      subscriptions.forEach((s) => void s.then((off) => off()));
    };
  }, []);

  return (
    <dialog
      ref={ref}
      className="phone"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <header>
        <span className="badge">
          <Icon name="phone" size={20} />
        </span>
        <div>
          <h2>Get screenshots from your phone</h2>
          <p>No app and no account: your phone's camera and browser are enough, and nothing goes through the internet.</p>
        </div>
      </header>
      {problem && <p className="bad">{problem}</p>}
      <div className="how">
        <div className="code">
          {session ? <Qr size={session.size} code={session.code} /> : <span className="qr wait" />}
          {session && (
            <small className="selectable" translate="no">
              {session.address}
            </small>
          )}
        </div>
        <ol className="steps">
          <Step n={1} done={connected} title="Use the same Wi-Fi">
            Your phone and this computer on the same network, with mobile data off.
          </Step>
          <Step n={2} done={connected} title={connected ? "Your phone is connected" : "Scan the code"}>
            {connected ? "The page is open on your phone." : "Open the phone's camera, point it at the code, and tap the link that appears."}
          </Step>
          <Step n={3} done={received.length > 0} title="Choose screenshots">
            On the page, tap Choose screenshots and pick as many as you like.
          </Step>
          <Step n={4} done={received.length > 0} title={received.length ? `${plural(received.length, "screenshot")} received` : "They arrive here"}>
            {received.length ? received.slice(0, 3).join(", ") + (received.length > 3 ? "…" : "") : "Straight into your library, ready to search."}
          </Step>
        </ol>
      </div>
      <details className="trouble">
        <summary>Nothing happens on the phone?</summary>
        <ul>
          <li>Check that the phone is on the same Wi-Fi as this computer, and that mobile data is off.</li>
          <li>
            If Windows asked whether ScreenVault may use your network and you closed it: open Start, search for "Allow an app through Windows
            Firewall", click Change settings, tick Private next to ScreenVault, then OK.
          </li>
          <li>Your Wi-Fi may be set as a public network: open Settings, Network and internet, Wi-Fi, your network, and choose Private network.</li>
          <li>Some guest and office networks keep devices apart. Then it cannot work there.</li>
        </ul>
      </details>
      <footer>
        <span className="hint">The page closes when you close this window.</span>
        <button className="primary" onClick={onClose} autoFocus>
          Done
        </button>
      </footer>
    </dialog>
  );
}
