import { useEffect, useRef, useState } from "react";
import { api, fullUrl, type Item } from "../api";
import { attempt, toast } from "../overlays";
import { Icon } from "./Icon";

/** m:ss.t */
const exact = (ms: number) => {
  const tenths = Math.round(ms / 100);
  return `${Math.floor(tenths / 600)}:${String(Math.floor(tenths / 10) % 60).padStart(2, "0")}.${tenths % 10}`;
};

/**
 * Cuts the start and end off a video or GIF. The part that is kept is saved as a new recording next to the
 * original, which stays as it is.
 */
export function Trim({ item, onClose, onDone }: { item: Item; onClose: () => void; onDone: (id: number) => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const [length, setLength] = useState(item.duration ?? 0);
  const [from, setFrom] = useState(0);
  const [to, setTo] = useState(item.duration ?? 0);
  const [busy, setBusy] = useState(false);
  const isVideo = item.fileFormat === "mp4";
  useEffect(() => ref.current?.showModal(), []);
  useEffect(() => {
    // Imported GIFs have no length in the library: the file knows.
    if (isVideo || item.duration !== null) return;
    void attempt(api.gifLength(item.id)).then((ms) => {
      if (ms) {
        setLength(ms);
        setTo(ms);
      }
    });
  }, [isVideo, item.id, item.duration]);

  const show = (ms: number) => {
    const v = video.current;
    if (v) {
      v.pause();
      v.currentTime = ms / 1000;
    }
  };
  const play = () => {
    const v = video.current;
    if (!v) return;
    v.currentTime = from / 1000;
    void v.play();
  };
  const save = async () => {
    setBusy(true);
    const id = await attempt(api.trim(item.id, Math.round(from), Math.round(to)));
    setBusy(false);
    if (id === undefined) return;
    toast("Trimmed copy saved", { detail: "The original stays as it was." });
    onDone(id);
  };
  const kept = to - from;

  return (
    <dialog
      ref={ref}
      className="trim"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onClose();
      }}
    >
      <h2>{isVideo ? "Trim the video" : "Trim the GIF"}</h2>
      <p>Choose where it starts and ends. The part you keep is saved as a new copy; the original stays as it is.</p>
      <div className="stage">
        {isVideo ? (
          <video
            ref={video}
            src={fullUrl(item.id)}
            preload="auto"
            onLoadedMetadata={(e) => {
              const ms = Math.round(e.currentTarget.duration * 1000);
              if (Number.isFinite(ms) && ms > 0) {
                setLength(ms);
                setTo((t) => (t > 0 && t <= ms ? t : ms));
              }
            }}
            onTimeUpdate={(e) => {
              if (e.currentTarget.currentTime * 1000 >= to) e.currentTarget.pause();
            }}
          />
        ) : (
          <img src={fullUrl(item.id)} alt={item.filename} />
        )}
      </div>
      {length > 0 ? (
        <>
          <label className="range">
            <span>Starts at {exact(from)}</span>
            <input
              type="range"
              min={0}
              max={length}
              step={100}
              value={from}
              disabled={busy}
              onChange={(e) => {
                const v = Math.min(Number(e.target.value), to - 100);
                setFrom(v);
                show(v);
              }}
            />
          </label>
          <label className="range">
            <span>Ends at {exact(to)}</span>
            <input
              type="range"
              min={0}
              max={length}
              step={100}
              value={to}
              disabled={busy}
              onChange={(e) => {
                const v = Math.max(Number(e.target.value), from + 100);
                setTo(v);
                show(v);
              }}
            />
          </label>
          <p className="hint">
            Keeps {exact(kept)} of {exact(length)}.
          </p>
        </>
      ) : (
        <p className="hint">Reading the length…</p>
      )}
      <footer>
        {isVideo && (
          <button type="button" onClick={play} disabled={busy || length === 0}>
            <Icon name="play" size={14} filled />
            Play the part
          </button>
        )}
        <span className="grow" />
        <button type="button" onClick={onClose} disabled={busy}>
          Cancel
        </button>
        <button type="button" className="primary" onClick={() => void save()} disabled={busy || length === 0 || (from === 0 && to >= length)}>
          <Icon name="scissors" size={15} />
          {busy ? "Saving…" : "Save the trimmed copy"}
        </button>
      </footer>
    </dialog>
  );
}
