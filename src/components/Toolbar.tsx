import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import { type RefObject, useEffect, useState } from "react";
import { api, type CaptureMode, type Month, type Query, type Sort } from "../api";
import { daysBefore, month, monthOfYear, number, startOfDay } from "../format";
import { attempt } from "../overlays";
import { Icon, type IconName } from "./Icon";
import { Popover } from "./Popover";

export interface Filters {
  formats: string[];
  from: number | null;
  to: number | null;
  /** How the date range is shown, e.g. "March 2026". */
  dateLabel: string;
  /** Set for "last n days", so that a saved search moves along with the calendar. */
  lastDays: number | null;
}
export const NO_FILTERS: Filters = { formats: [], from: null, to: null, dateLabel: "", lastDays: null };

/** Brings a relative date range up to today. */
export function upToDate(f: Filters): Filters {
  return f.lastDays === null ? f : { ...f, from: daysBefore(startOfDay(Date.now()), f.lastDays - 1), to: null };
}

const FORMATS = ["png", "jpg", "webp", "gif", "bmp", "tiff"];
const nameOf = (format: string) => (format === "mp4" ? "Video" : format.toUpperCase());
export const CAPTURES: [CaptureMode, IconName, string][] = [
  ["screen", "image", "Whole screen, at once"],
  ["timer", "timer", "Screenshot with timer"],
  ["edit", "edit", "Draw or blur"],
  ["ink", "draw", "Draw on the screen"],
  ["steps", "guide", "Make a step guide"],
  ["text", "text", "Copy text"],
  ["table", "table", "Copy table"],
  ["scroll", "scroll", "Scrolling page"],
  ["video", "video", "Record video"],
  ["gif", "image", "Record GIF"],
];
const SORTS: [Sort, string][] = [
  ["newest", "Newest first"],
  ["oldest", "Oldest first"],
  ["name", "Name"],
  ["size", "Largest first"],
];

interface Props {
  /** Opens the window that takes screenshots from a phone. */
  onPhone: () => void;
  title: string;
  text: string;
  onText: (t: string) => void;
  searchRef: RefObject<HTMLInputElement | null>;
  /** Shortcut for the search box, shown inside it. */
  searchKeys: string;
  query: Query;
  onSort: (s: Sort) => void;
  filters: Filters;
  onFilters: (f: Filters) => void;
  /** A date written in the search, as understood, or empty. */
  dated: string;
  /** Search for that date word as a word instead. */
  onLiteral: () => void;
  layout: "grid" | "list";
  onLayout: (l: "grid" | "list") => void;
  total: number | null;
  /** Ranking was requested, but there were too many matches to rank. */
  tooManyToRank: boolean;
  /** Absent when there is nothing worth saving. */
  onSave?: () => void;
}

export async function pickAndImport(folder: boolean) {
  const picked = await open(
    folder
      ? { directory: true, title: t("Import a folder") }
      : { multiple: true, title: t("Import images"), filters: [{ name: t("Images and PDFs"), extensions: [...FORMATS, "jpeg", "tif", "pdf"] }] },
  );
  const paths = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
  if (paths.length) await attempt(api.import(paths));
}

export function Toolbar(p: Props) {
  const { filters, onFilters } = p;
  const searching = p.text.trim() !== "";
  const sorts: [Sort, string][] = searching ? [["relevance", "Best match"], ...SORTS] : SORTS;
  return (
    <header className="toolbar">
      <div className="row top">
        <div className="heading">
          <h1>{p.title}</h1>
          <span className="count" aria-live="polite">
            {p.total !== null && number(p.total)}
          </span>
        </div>
        <div className="search">
          <Icon name="search" />
          <input
            ref={p.searchRef}
            value={p.text}
            placeholder="Search by text, name, tag, or what a picture shows"
            aria-label="Search"
            spellCheck={false}
            onFocus={() => void api.picturesWarm()}
            onChange={(e) => p.onText(e.target.value)}
          />
          {p.text ? (
            <button className="icon" onClick={() => (p.onText(""), p.searchRef.current?.focus())} aria-label="Clear search">
              <Icon name="close" size={15} />
            </button>
          ) : (
            p.searchKeys && <kbd>{p.searchKeys.replaceAll("+", " ")}</kbd>
          )}
        </div>
        <div className="actions">
          <Popover label="Import" button={<><Icon name="import" />Import</>}>
            {(close) => (
              <div className="menu">
                <button onClick={() => (close(), void pickAndImport(false))}>Images…</button>
                <button onClick={() => (close(), void pickAndImport(true))}>Folder…</button>
                <button onClick={() => (close(), p.onPhone())}>From your phone…</button>
              </div>
            )}
          </Popover>
          <div className="split">
            <button className="primary" onClick={() => attempt(api.capture())}>
              <Icon name="camera" />
              Capture
            </button>
            <Popover className="primary" label="More ways to capture" button={<Icon name="down" size={14} />}>
              {(close) => (
                <div className="menu">
                  {CAPTURES.map(([mode, icon, name]) => (
                    <button key={mode} onClick={() => (close(), void attempt(api.capture(mode)))}>
                      <Icon name={icon} size={16} />
                      {name}
                    </button>
                  ))}
                </div>
              )}
            </Popover>
          </div>
        </div>
      </div>
      <div className="row sub">
        <div className="chips">
          {p.dated && <Chip text={p.dated} onClear={p.onLiteral} />}
          {filters.dateLabel && (
            <Chip text={filters.dateLabel} onClear={() => onFilters({ ...filters, from: null, to: null, dateLabel: "", lastDays: null })} />
          )}
          {filters.formats.map((f) => (
            <Chip
              key={f}
              text={nameOf(f)}
              onClear={() => onFilters({ ...filters, formats: filters.formats.filter((x) => x !== f) })}
            />
          ))}
        </div>
        {p.onSave && (
          <button className="quiet" onClick={p.onSave} title="Save this search in the sidebar">
            <Icon name="bookmark" size={16} />
            Save
          </button>
        )}
        <Popover className="quiet" label="Jump to a date" button={<><Icon name="calendar" size={16} />Date</>}>
          {(close) => <DatePanel filters={filters} onFilters={(f) => (onFilters(f), close())} />}
        </Popover>
        <Popover className="quiet" label="Filter by file type" button={<><Icon name="filter" size={16} />Type</>}>
          {() => (
            <div className="menu">
              {[...FORMATS, "mp4", "pdf"].map((f) => (
                <label key={f} className="check">
                  <input
                    type="checkbox"
                    checked={filters.formats.includes(f)}
                    onChange={(e) =>
                      onFilters({
                        ...filters,
                        formats: e.target.checked ? [...filters.formats, f] : filters.formats.filter((x) => x !== f),
                      })
                    }
                  />
                  <span>{nameOf(f)}</span>
                </label>
              ))}
            </div>
          )}
        </Popover>
        <select
          value={p.query.sort}
          aria-label="Sort by"
          title={p.tooManyToRank ? "Too many matches to rank, so the newest are shown first" : "Sort by"}
          onChange={(e) => p.onSort(e.target.value as Sort)}
        >
          {sorts.map(([value, name]) => (
            <option key={value} value={value}>
              {value === "relevance" && p.tooManyToRank ? "Best match (newest)" : name}
            </option>
          ))}
        </select>
        <div className="segmented" role="group" aria-label="Layout">
          {(["grid", "list"] as const).map((l) => (
            <button
              key={l}
              aria-pressed={p.layout === l}
              aria-label={l === "grid" ? "Grid" : "List"}
              title={l === "grid" ? "Grid" : "List"}
              onClick={() => p.onLayout(l)}
            >
              <Icon name={l} size={16} />
            </button>
          ))}
        </div>
      </div>
    </header>
  );
}

function Chip({ text, onClear }: { text: string; onClear: () => void }) {
  return (
    <button className="chip" onClick={onClear} title="Remove filter">
      {text}
      <Icon name="close" size={12} />
    </button>
  );
}

const toInput = (ms: number | null) => {
  if (ms === null) return "";
  const d = new Date(ms);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
const fromInput = (s: string) => (s ? new Date(`${s}T00:00:00`).getTime() : null);

function DatePanel({ filters, onFilters }: { filters: Filters; onFilters: (f: Filters) => void }) {
  const [months, setMonths] = useState<Month[]>([]);
  const [from, setFrom] = useState(toInput(filters.from));
  const [to, setTo] = useState(filters.to === null ? "" : toInput(daysBefore(startOfDay(filters.to), 1)));
  useEffect(() => void attempt(api.timeline()).then((m) => m && setMonths(m)), []);
  const presets: [string, number][] = [
    ["Today", 1],
    ["Last 7 days", 7],
    ["Last 30 days", 30],
    ["Last 12 months", 365],
  ];
  const pick = (dateLabel: string, from: number | null, to: number | null) =>
    onFilters({ ...filters, from, to, dateLabel, lastDays: null });
  const years = [...new Set(months.map((m) => m.year))];
  const start = fromInput(from);
  const lastDay = fromInput(to);
  return (
    <div className="dates">
      <div className="menu">
        {presets.map(([name, lastDays]) => (
          <button key={name} onClick={() => onFilters(upToDate({ ...filters, dateLabel: name, lastDays }))}>
            {name}
          </button>
        ))}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const label =
            from && to ? `${from} to ${to}` : from ? `From ${from}` : `Until ${to}`;
          pick(label, start, lastDay === null ? null : daysBefore(lastDay, -1));
        }}
      >
        <input type="date" value={from} max={to || undefined} onChange={(e) => setFrom(e.target.value)} aria-label="From" />
        <input type="date" value={to} min={from || undefined} onChange={(e) => setTo(e.target.value)} aria-label="To" />
        <button disabled={(!from && !to) || (start !== null && lastDay !== null && start > lastDay)}>Apply</button>
      </form>
      <div className="months">
        {years.map((y) => (
          <div key={y}>
            <h4>{y}</h4>
            {months
              .filter((m) => m.year === y)
              .map((m) => (
                <button key={m.month} onClick={() => pick(month(m.year, m.month), m.from, m.to)}>
                  {monthOfYear(m.month)}
                  <small>{number(m.count)}</small>
                </button>
              ))}
          </div>
        ))}
      </div>
    </div>
  );
}
