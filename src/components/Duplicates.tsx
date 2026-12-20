import { useCallback, useEffect, useState } from "react";
import { api, type DuplicateReport, type Item } from "../api";
import { briefDate, bytes, number, plural } from "../format";
import { attempt } from "../overlays";
import { Icon } from "./Icon";
import { Thumb } from "./Gallery";

const LEVELS = [
  { distance: 2, name: "Nearly identical" },
  { distance: 5, name: "Similar" },
  { distance: 7, name: "Loosely similar" },
];

interface Props {
  onZoom: (item: Item) => void;
  /** Asks for confirmation and deletes; resolves with the ids that are gone. */
  onDelete: (ids: number[]) => Promise<number[]>;
}

export function Duplicates({ onZoom, onDelete }: Props) {
  const [exact, setExact] = useState(true);
  const [level, setLevel] = useState(1);
  const [report, setReport] = useState<DuplicateReport | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());

  const load = useCallback(async () => {
    setReport(null);
    setPicked(new Set());
    const r = await attempt(api.duplicates(exact, LEVELS[level].distance));
    setReport(r ?? { groups: [], totalGroups: 0, reclaimableBytes: 0 });
  }, [exact, level]);
  useEffect(() => void load(), [load]);

  const toggle = (id: number) => {
    const next = new Set(picked);
    if (!next.delete(id)) next.add(id);
    setPicked(next);
  };
  /** Selects everything but one image of each group. */
  const keep = (better: (a: Item, b: Item) => boolean) => {
    const next = new Set<number>();
    for (const g of report?.groups ?? []) {
      const best = g.items.reduce((a, b) => (better(b, a) ? b : a));
      g.items.forEach((i) => i !== best && next.add(i.id));
    }
    setPicked(next);
  };
  const emptied = (report?.groups ?? []).filter((g) => g.items.every((i) => picked.has(i.id))).length;

  return (
    <div className="page duplicates">
      <header>
        <h1>Duplicates</h1>
        <p>Nothing is ever deleted automatically. Select the images you do not need, then review and confirm.</p>
        <div className="row">
          <div className="segmented text" role="group" aria-label="Kind of duplicates">
            <button aria-pressed={exact} onClick={() => setExact(true)}>
              Identical files
            </button>
            <button aria-pressed={!exact} onClick={() => setExact(false)}>
              Similar images
            </button>
          </div>
          {!exact && (
            <select value={level} onChange={(e) => setLevel(Number(e.target.value))} aria-label="Similarity">
              {LEVELS.map((l, i) => (
                <option key={l.name} value={i}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
          <span className="spacer" />
          {!!report?.groups.length && (
            <>
              <button onClick={() => keep((a, b) => a.capturedAt < b.capturedAt)}>Select all but oldest</button>
              <button onClick={() => keep((a, b) => a.width * a.height > b.width * b.height)}>Select all but largest</button>
            </>
          )}
        </div>
      </header>
      <div className="scroll">
        {report === null && <p className="hint">Comparing images…</p>}
        {report?.groups.length === 0 && (
          <div className="empty">
            <Icon name="check" size={34} />
            <h2>{exact ? "No identical files" : "No similar images"}</h2>
            <p>{exact ? "Every image in your library is unique." : "Try a looser similarity setting to find more."}</p>
          </div>
        )}
        {!!report?.groups.length && (
          <p className="hint">
            {plural(report.totalGroups, "group")}
            {report.reclaimableBytes > 0 && `, up to ${bytes(report.reclaimableBytes)} can be freed`}
            {report.totalGroups > report.groups.length && `. Showing the newest ${number(report.groups.length)}.`}
          </p>
        )}
        {report?.groups.map((g) => (
          <section key={g.items[0]?.id} className="group">
            {g.items.map((i) => (
              <div key={i.id} className={picked.has(i.id) ? "card selected" : "card"}>
                <button className="hit" onClick={() => toggle(i.id)} onDoubleClick={() => onZoom(i)} aria-label={`Select ${i.filename}`}>
                  <Thumb item={i} />
                  <span className="caption">
                    <span className="name" title={i.filename}>
                      {i.filename}
                    </span>
                    <span className="meta">
                      {i.width} × {i.height}, {bytes(i.fileSize)}
                    </span>
                    <span className="meta">{briefDate(i.capturedAt)}</span>
                  </span>
                </button>
                <input type="checkbox" className="pick" checked={picked.has(i.id)} onChange={() => toggle(i.id)} aria-label={`Select ${i.filename}`} />
              </div>
            ))}
          </section>
        ))}
      </div>
      {picked.size > 0 && (
        <div className="actionbar">
          <span>
            {number(picked.size)} selected
            {emptied > 0 && <b className="warn">{plural(emptied, "group")} would lose every copy</b>}
          </span>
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
