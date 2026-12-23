import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api, EVERYTHING, type Item, type SettingsView } from "./api";
import { Thumb } from "./components/Gallery";
import { briefDate } from "./format";
import { applyView } from "./useSettings";

const SHOWN = 10;
const COLUMNS = 5;

/** The window behind the paste shortcut: the latest screenshots, one click from the program in front. */
export function PastePicker() {
  const [items, setItems] = useState<Item[]>([]);
  const [at, setAt] = useState(0);
  const [note, setNote] = useState("");

  const load = useCallback(async () => {
    try {
      const page = await api.search({ ...EVERYTHING, sort: "newest" }, null, SHOWN, true);
      setItems(page.items);
      setAt(0);
      setNote("");
    } catch (e) {
      setNote(String(e));
    }
  }, []);

  useEffect(() => {
    const subscriptions = [
      listen("paste-shown", () => void load()),
      listen<SettingsView>("settings-changed", (e) => applyView(e.payload)),
    ];
    void api.settings().then((v) => applyView(v));
    void load();
    return () => subscriptions.forEach((s) => void s.then((off) => off()));
  }, [load]);

  const pick = async (item: Item | undefined, paste: boolean) => {
    if (!item) return;
    try {
      await api.pastePick(item.id, paste);
    } catch (e) {
      setNote(String(e));
    }
  };

  return (
    <div
      className="paste"
      tabIndex={-1}
      ref={(e) => e?.focus()}
      onKeyDown={(e) => {
        const n = "1234567890".indexOf(e.key);
        if (e.key === "Escape") void api.hidePaste();
        else if (n >= 0 && !e.ctrlKey && !e.altKey) void pick(items[n], !e.shiftKey);
        else if (e.key === "ArrowRight") setAt(Math.min(at + 1, items.length - 1));
        else if (e.key === "ArrowLeft") setAt(Math.max(at - 1, 0));
        else if (e.key === "ArrowDown") setAt(Math.min(at + COLUMNS, items.length - 1));
        else if (e.key === "ArrowUp") setAt(Math.max(at - COLUMNS, 0));
        else if (e.key === "Enter") void pick(items[at], !e.shiftKey);
        else return;
        e.preventDefault();
      }}
    >
      <header>
        <b>Paste a screenshot</b>
        <span>into the program you were in</span>
      </header>
      <div className="paste-grid" role="listbox" aria-label="Latest screenshots">
        {items.map((item, n) => (
          <button
            key={item.id}
            role="option"
            tabIndex={-1}
            aria-selected={n === at}
            title={`${item.filename}\n${briefDate(item.capturedAt)}`}
            onPointerMove={() => n !== at && setAt(n)}
            onClick={(e) => void pick(item, !e.shiftKey)}
          >
            <Thumb item={item} />
            <kbd>{(n + 1) % 10}</kbd>
          </button>
        ))}
        {!items.length && !note && <p className="hint">No screenshots yet.</p>}
      </div>
      <footer>
        {note ? (
          <span className="warn">{note}</span>
        ) : (
          <>
            <span>
              <kbd>Click</kbd> or <kbd>1</kbd>–<kbd>0</kbd> Paste
            </span>
            <span>
              <kbd>Shift</kbd> Only copy
            </span>
            <span>
              <kbd>Esc</kbd> Close
            </span>
          </>
        )}
      </footer>
    </div>
  );
}
