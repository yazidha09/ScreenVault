import { useEffect, useMemo, useRef, useState } from "react";
import { ACTIONS, FIXED, keysFor } from "../actions";
import { Icon, type IconName } from "./Icon";

export interface Command {
  id: string;
  title: string;
  group: string;
  icon?: IconName;
  color?: string | null;
  keys?: string;
  run: () => unknown;
}

export function Keys({ combo }: { combo: string }) {
  if (!combo) return null;
  return (
    <span className="keys">
      {combo.split("+").map((k) => (
        <kbd key={k}>{k}</kbd>
      ))}
    </span>
  );
}

/** Every word must occur; titles that start with the text come first. */
function match(commands: Command[], text: string): Command[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return commands;
  const rank = (c: Command) => {
    const title = c.title.toLowerCase();
    return title.startsWith(words[0]) ? 0 : title.includes(` ${words[0]}`) ? 1 : 2;
  };
  return commands
    .filter((c) => {
      const all = `${c.group} ${c.title}`.toLowerCase();
      return words.every((w) => all.includes(w));
    })
    .sort((a, b) => rank(a) - rank(b));
}

interface Props {
  commands: Command[];
  onSearch: (text: string) => void;
  onClose: () => void;
}

export function Palette({ commands, onSearch, onClose }: Props) {
  const [text, setText] = useState("");
  const [at, setAt] = useState(0);
  const dialog = useRef<HTMLDialogElement>(null);
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => dialog.current?.showModal(), []);

  const shown = useMemo(() => {
    const found = match(commands, text).slice(0, 60);
    const query = text.trim();
    if (query)
      found.push({ id: "find", group: "Search", title: `Search for “${query}”`, icon: "search", run: () => onSearch(query) });
    return found;
  }, [commands, text, onSearch]);
  const current = Math.min(at, shown.length - 1);
  useEffect(() => {
    list.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [current, shown]);

  const run = (c: Command | undefined) => {
    if (!c) return;
    onClose();
    // After the dialog has closed, so that what it opens can take the focus.
    setTimeout(c.run);
  };
  return (
    <dialog
      ref={dialog}
      className="palette"
      aria-label="Command palette"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "ArrowDown") setAt((current + 1) % shown.length);
        else if (e.key === "ArrowUp") setAt((current - 1 + shown.length) % shown.length);
        else if (e.key === "Enter") run(shown[current]);
        else return;
        e.preventDefault();
      }}
    >
      <input
        value={text}
        placeholder="Type a command, collection or search"
        aria-label="Command"
        autoFocus
        spellCheck={false}
        onChange={(e) => {
          setText(e.target.value);
          setAt(0);
        }}
      />
      <div className="results" role="listbox" ref={list}>
        {shown.map((c, i) => (
          <button
            key={c.id}
            role="option"
            aria-selected={i === current}
            tabIndex={-1}
            onPointerMove={() => i !== current && setAt(i)}
            onClick={() => run(c)}
          >
            <span style={{ color: c.color ?? undefined, display: "flex" }}>
              <Icon name={c.icon ?? "right"} size={16} />
            </span>
            <span>{c.title}</span>
            {c.keys ? <Keys combo={c.keys} /> : <small>{c.group}</small>}
          </button>
        ))}
      </div>
    </dialog>
  );
}

/** Overview of every shortcut, with the user's own changes applied. */
export function ShortcutHelp(p: { custom: Record<string, string>; globals: [string, string][]; onEdit: () => void; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  const groups = [...new Set(ACTIONS.map((a) => a.group))];
  const section = (title: string, rows: [string, string][]) => (
    <section key={title}>
      <h3>{title}</h3>
      {rows.map(([keys, what]) => (
        <div key={what}>
          <span>{what}</span>
          <Keys combo={keys} />
        </div>
      ))}
    </section>
  );
  return (
    <dialog
      ref={dialog}
      className="help"
      aria-label="Shortcuts"
      onCancel={(e) => {
        e.preventDefault();
        p.onClose();
      }}
      onClick={(e) => e.target === e.currentTarget && p.onClose()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "F1") {
          e.preventDefault();
          p.onClose();
        }
      }}
    >
      <header>
        <h2>Shortcuts</h2>
        <button onClick={p.onEdit}>Customize…</button>
        <button className="icon" onClick={p.onClose} aria-label="Close" autoFocus>
          <Icon name="close" size={16} />
        </button>
      </header>
      <div className="columns">
        {section("In any program", p.globals.filter(([keys]) => keys))}
        {groups.map((g) =>
          section(
            g,
            ACTIONS.filter((a) => a.group === g)
              .map((a): [string, string] => [keysFor(a.id, p.custom), a.title])
              .filter(([keys]) => keys),
          ),
        )}
        {section("Always", FIXED)}
      </div>
    </dialog>
  );
}
