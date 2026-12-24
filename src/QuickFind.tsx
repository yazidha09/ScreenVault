import { listen } from "@tauri-apps/api/event";
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { api, CANCELLED, EVERYTHING, type Item, type Section, type SettingsView } from "./api";
import { Icon } from "./components/Icon";
import { matchHeading, Thumb } from "./components/Gallery";
import { datesIn } from "./dates";
import { briefDate, DATE_NAMES } from "./format";
import { applyView } from "./useSettings";

const RESULTS = 30;

/** The small window behind the global shortcut: find, copy, gone. */
export function QuickFind() {
  const [text, setText] = useState("");
  const [items, setItems] = useState<Item[]>([]);
  const [sections, setSections] = useState<Section[]>([]);
  const [at, setAt] = useState(0);
  const [note, setNote] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const request = useRef(0);

  const search = useCallback(async (text: string) => {
    const mine = ++request.current;
    try {
      // "receipt yesterday": the date becomes a filter, as in the main window.
      const dated = datesIn(text, DATE_NAMES);
      const words = dated ? dated.text : text;
      const query = { ...EVERYTHING, text: words, sort: words ? ("relevance" as const) : ("newest" as const), from: dated?.from ?? null, to: dated?.to ?? null };
      const page = await api.search(query, null, RESULTS, true);
      if (mine !== request.current) return;
      setItems(page.items);
      setSections(page.sections);
      setAt(0);
      setNote("");
    } catch (e) {
      if (mine === request.current && e !== CANCELLED) setNote(String(e));
    }
  }, []);

  useEffect(() => {
    const t = setTimeout(() => void search(text.trim()), text ? 70 : 0);
    return () => clearTimeout(t);
  }, [text, search]);

  useEffect(() => {
    const subscriptions = [
      // Each opening starts afresh, with new screenshots on top.
      listen("quick-shown", () => {
        setText("");
        void search("");
        input.current?.focus();
        void api.picturesWarm();
      }),
      listen<SettingsView>("settings-changed", (e) => applyView(e.payload)),
    ];
    void api.settings().then((v) => applyView(v));
    void api.picturesWarm();
    return () => subscriptions.forEach((s) => void s.then((off) => off()));
  }, [search]);

  useEffect(() => {
    list.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [at]);

  const item = items[at];
  const run = async (what: "image" | "text" | "open", target = item) => {
    if (!target) return;
    try {
      if (what === "open") return await api.showInMain(target.id);
      if (what === "image") await api.copyImage(target.id);
      else {
        const found = (await api.detail(target.id)).ocrText;
        if (!found) return setNote("There is no text in this image.");
        await api.copyText(found);
      }
      await api.hideQuick();
    } catch (e) {
      setNote(String(e));
    }
  };

  return (
    <div
      className="quick"
      onKeyDown={(e) => {
        if (e.key === "Escape") void api.hideQuick();
        else if (e.key === "ArrowDown") setAt(Math.min(at + 1, items.length - 1));
        else if (e.key === "ArrowUp") setAt(Math.max(at - 1, 0));
        else if (e.key === "Enter") void run(e.ctrlKey ? "text" : e.shiftKey ? "open" : "image");
        else return;
        e.preventDefault();
      }}
    >
      <div className="field-row">
        <Icon name="search" size={20} />
        <input
          ref={input}
          value={text}
          autoFocus
          spellCheck={false}
          placeholder="Find a screenshot"
          aria-label="Find a screenshot"
          onChange={(e) => setText(e.target.value)}
        />
      </div>
      <div className="quick-list" ref={list} role="listbox">
        {items.map((i, n) => (
          <Fragment key={i.id}>
          {sections.filter((s) => s.from === n).map((s) => (
            <h3 key={s.reason}>{matchHeading(s.reason, n === 0)}</h3>
          ))}
          <button
            role="option"
            tabIndex={-1}
            aria-selected={n === at}
            onPointerMove={() => n !== at && setAt(n)}
            onClick={() => void run("image", i)}
          >
            <Thumb item={i} />
            <span>
              <span className="name">{i.filename}</span>
              <span className="snippet">{i.snippet ?? ""}</span>
            </span>
            <small>{briefDate(i.capturedAt)}</small>
          </button>
          </Fragment>
        ))}
        {!items.length && text && <p className="hint">Nothing similar found.</p>}
      </div>
      <footer>
        {note ? (
          <span className="warn">{note}</span>
        ) : (
          <>
            <span>
              <kbd>Enter</kbd> Copy image
            </span>
            <span>
              <kbd>Ctrl Enter</kbd> Copy its text
            </span>
            <span>
              <kbd>Shift Enter</kbd> Open
            </span>
          </>
        )}
      </footer>
    </div>
  );
}
