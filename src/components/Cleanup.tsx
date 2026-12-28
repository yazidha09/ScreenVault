import { useCallback, useEffect, useState } from "react";
import { api, type CleanupReason, type Item } from "../api";
import { briefDate, bytes, number, plural } from "../format";
import { attempt } from "../overlays";
import { Icon } from "./Icon";
import { Thumb } from "./Gallery";

const REASONS: Record<CleanupReason, { title: string; why: string }> = {
  copies: { title: "The same file twice", why: "Exact copies of other screenshots. The first of each is not in this list and stays." },
  codes: { title: "Login and verification codes", why: "One-time codes from more than two days ago. They no longer work." },
  missing: { title: "Files that are gone", why: "Their files were deleted or moved elsewhere. Removing them from the library deletes nothing." },
  large: { title: "Large recordings", why: "Videos and GIFs of 50 MB or more." },
  old: { title: "More than a year old, never organized", why: "Not a favorite, in no collection, without tags." },
};
/** Shown per group; all of them can still be selected. */
const SHOWN = 60;

interface Group {
  reason: CleanupReason;
  ids: number[];
  bytes: number;
  items: Item[];
}

interface Props {
  onZoom: (item: Item) => void;
  /** Asks for confirmation and deletes; resolves with the ids that are gone. */
  onDelete: (ids: number[]) => Promise<number[]>;
}

/** Suggestions only: nothing goes until the user selects it and confirms. Favorites and organized ones are never suggested. */
export function Cleanup({ onZoom, onDelete }: Props) {
  const [groups, setGroups] = useState<Group[] | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());

  const load = useCallback(async () => {
    setGroups(null);
    setPicked(new Set());
    const found = (await attempt(api.cleanup())) ?? [];
    const withItems = await Promise.all(found.map(async (g) => ({ ...g, items: (await attempt(api.items(g.ids.slice(0, SHOWN)))) ?? [] })));
    setGroups(withItems);
  }, []);
  useEffect(() => void load(), [load]);

  const toggle = (id: number) => {
    const next = new Set(picked);
    if (!next.delete(id)) next.add(id);
    setPicked(next);
  };
  const pickGroup = (g: Group, on: boolean) => {
    const next = new Set(picked);
    g.ids.forEach((id) => (on ? next.add(id) : next.delete(id)));
    setPicked(next);
  };
  const freed = (groups ?? []).reduce((sum, g) => sum + (g.ids.every((id) => picked.has(id)) ? g.bytes : 0), 0);

  return (
    <div className="page duplicates cleanup">
      <header>
        <h1>Clean up</h1>
        <p>Suggestions only. Nothing is deleted until you select it and confirm, and favorites and screenshots you organized are never suggested.</p>
      </header>
      <div className="scroll">
        {groups === null && <p className="hint">Looking through your library…</p>}
        {groups?.length === 0 && (
          <div className="empty">
            <Icon name="check" size={34} />
            <h2>Nothing to clean up</h2>
            <p>No copies, old codes, missing files or forgotten screenshots.</p>
          </div>
        )}
        {groups?.map((g) => {
          const all = g.ids.every((id) => picked.has(id));
          return (
            <section key={g.reason} className="cleanup-group">
              <header>
                <div>
                  <h2>{REASONS[g.reason].title}</h2>
                  <p className="hint">
                    <b>{g.bytes > 0 && g.reason !== "missing" ? `${plural(g.ids.length, "screenshot")} · ${bytes(g.bytes)}` : plural(g.ids.length, "screenshot")}</b>
                    <span>{REASONS[g.reason].why}</span>
                  </p>
                </div>
                <button onClick={() => pickGroup(g, !all)}>{all ? "Clear" : "Select all"}</button>
              </header>
              <div className="group">
                {g.items.map((i) => (
                  <div key={i.id} className={picked.has(i.id) ? "card selected" : "card"}>
                    <button className="hit" onClick={() => toggle(i.id)} onDoubleClick={() => onZoom(i)} aria-label={`Select ${i.filename}`}>
                      <Thumb item={i} />
                      <span className="caption">
                        <span className="name" title={i.filename}>
                          {i.filename}
                        </span>
                        <span className="meta">
                          {briefDate(i.capturedAt)}, {bytes(i.fileSize)}
                        </span>
                      </span>
                    </button>
                    <input type="checkbox" className="pick" checked={picked.has(i.id)} onChange={() => toggle(i.id)} aria-label={`Select ${i.filename}`} />
                  </div>
                ))}
              </div>
              {g.ids.length > g.items.length && <p className="hint">{`And ${number(g.ids.length - g.items.length)} more, selected with Select all.`}</p>}
            </section>
          );
        })}
      </div>
      {picked.size > 0 && (
        <div className="actionbar">
          <span>{number(picked.size)} selected</span>
          {freed > 0 && <span className="meta">{bytes(freed)}</span>}
          <button onClick={() => setPicked(new Set())}>Clear</button>
          <button
            className="danger"
            onClick={async () => {
              if ((await onDelete([...picked])).length) void load();
            }}
          >
            <Icon name="trash" size={16} />
            Delete…
          </button>
        </div>
      )}
    </div>
  );
}
