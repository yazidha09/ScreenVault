import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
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

/**
 * Screenshots from a phone, over the home network: the phone scans the code and sends pictures from its
 * browser. The page exists while this window is open.
 */
export function PhoneDialog({ onClose }: { onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const [session, setSession] = useState<PhoneSession | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [received, setReceived] = useState<string[]>([]);

  useEffect(() => {
    ref.current?.showModal();
    api.phoneStart().then(setSession, (e) => setProblem(String(e)));
    const subscriptions = [
      listen<string>("phone-received", (e) => setReceived((r) => [e.payload, ...r])),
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
      <h2>Get screenshots from your phone</h2>
      <p>Scan this code with your phone's camera. A page opens where you choose screenshots, and they come straight here over your Wi-Fi.</p>
      {problem && <p className="bad">{problem}</p>}
      {session && (
        <div className="code">
          <Qr size={session.size} code={session.code} />
          <small className="selectable" translate="no">
            {session.address}
          </small>
        </div>
      )}
      {!session && !problem && <p className="hint">Opening the page…</p>}
      <ul className="tips">
        <li>Your phone and this computer must be on the same Wi-Fi.</li>
        <li>If Windows asks whether ScreenVault may use your network, choose Allow.</li>
        <li>Nothing goes through the internet. The page closes when you close this window.</li>
      </ul>
      {received.length > 0 && (
        <div className="received">
          <b>
            <Icon name="check" size={15} />
            {`${plural(received.length, "screenshot")} received`}
          </b>
          <ul>
            {received.slice(0, 6).map((name, i) => (
              <li key={i} translate="no">
                {name}
              </li>
            ))}
          </ul>
        </div>
      )}
      <footer>
        <button className="primary" onClick={onClose}>
          Done
        </button>
      </footer>
    </dialog>
  );
}
