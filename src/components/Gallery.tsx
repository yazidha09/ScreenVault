import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type Item, type Section, thumbUrl } from "../api";
import { briefDate, bytes, clock, timelineSections } from "../format";
import { Icon } from "./Icon";

/** Space between cards, and around them, for each setting of Appearance, Spacing. */
const SPACING = { compact: [8, 16], normal: [16, 24], roomy: [24, 32] } as const;
const CAPTION = 50;
const HEADING = 44;
const LIST_ROW = 66;

/** Heading for results that do not match exactly; `alone` if there are no exact ones. */
export const matchHeading = (reason: Section["reason"], alone: boolean) =>
  reason === "picture"
    ? alone ? "No text matches. These pictures look like it:" : "Pictures that look like it"
    : alone ? "No exact matches. These are close:" : "Similar words";

type Row = { heading: string } | { start: number; end: number };

interface Props {
  items: Item[];
  layout: "grid" | "list";
  /** Smallest card width in the grid. */
  cardSize: number;
  density: keyof typeof SPACING;
  wholeImages: boolean;
  captions: boolean;
  /** Ctrl+wheel: 1 for larger, -1 for smaller. */
  onResize: (direction: number) => void;
  /** Show timeline sections; only meaningful when sorted by date. */
  sections: boolean;
  /** Where results begin that do not match exactly; shown under their own headings. */
  matchSections: Section[];
  openId: number | null;
  selected: ReadonlySet<number>;
  hasMore: boolean;
  atTop: { current: boolean };
  /** Changes when a different list is shown, which starts at the top. */
  listKey: string;
  onOpen: (id: number | null) => void;
  onZoom: (id: number) => void;
  onSelect: (id: number, range: boolean) => void;
  onLoadMore: () => void;
  empty: ReactNode;
}

export function Gallery(p: Props) {
  const { items, layout, openId, onOpen, onZoom, onSelect, onLoadMore } = p;
  const scroller = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [GAP, PAD] = SPACING[p.density] ?? SPACING.normal;

  useLayoutEffect(() => {
    const el = scroller.current!;
    const measure = () => setWidth(el.clientWidth - PAD * 2);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [PAD]);

  const { onResize } = p;
  useEffect(() => {
    const el = scroller.current!;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      onResize(e.deltaY < 0 ? 1 : -1);
    };
    el.addEventListener("wheel", onWheel, { passive: false }); // React's own listener cannot prevent zooming
    return () => el.removeEventListener("wheel", onWheel);
  }, [onResize]);

  const columns = layout === "list" ? 1 : Math.max(1, Math.floor((width + GAP) / (p.cardSize + GAP)));
  const cardWidth = (width - GAP * (columns - 1)) / columns;
  const rowHeight = layout === "list" ? LIST_ROW : Math.round(cardWidth * 0.625) + (p.captions ? CAPTION : 0) + GAP;

  const rows = useMemo(() => {
    const out: Row[] = [];
    const dateOf = p.sections ? timelineSections() : () => "";
    const sectionOf = (i: number) => {
      const inexact = p.matchSections.findLast((s) => i >= s.from);
      return inexact ? matchHeading(inexact.reason, inexact.from === 0) : dateOf(items[i].capturedAt);
    };
    let start = 0;
    while (start < items.length) {
      const heading = sectionOf(start);
      let end = start + 1;
      while (end < items.length && sectionOf(end) === heading) end++;
      if (heading) out.push({ heading });
      for (let i = start; i < end; i += columns) out.push({ start: i, end: Math.min(i + columns, end) });
      start = end;
    }
    return out;
  }, [items, columns, p.sections, p.matchSections]);

  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => ("heading" in rows[i] ? HEADING : rowHeight),
    overscan: 4,
    paddingStart: rows[0] && "heading" in rows[0] ? 4 : 16,
    paddingEnd: 90,
  });
  useLayoutEffect(() => virtual.measure(), [virtual, rows, rowHeight]);
  useLayoutEffect(() => void (scroller.current!.scrollTop = 0), [p.listKey]);

  const visible = virtual.getVirtualItems();
  const last = visible.at(-1)?.index ?? 0;
  useEffect(() => {
    if (p.hasMore && rows.length - last < 12) onLoadMore();
  }, [p.hasMore, rows.length, last, onLoadMore]);

  // Arrow keys move through the rows as they are laid out, including short rows before a heading.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.altKey || document.querySelector("dialog[open], .lightbox")) return;
      if ((e.target as HTMLElement).closest("input, textarea, select")) return;
      const at = items.findIndex((i) => i.id === openId);
      if (e.key === "Enter" && at >= 0 && !(e.target as HTMLElement).closest("button")) return onZoom(items[at].id);
      const row = rows.findIndex((r) => "start" in r && at >= r.start && at < r.end);
      const vertical = (step: number) => {
        let r = row + step;
        while (rows[r] && "heading" in rows[r]) r += step;
        const from = rows[row];
        const target = rows[r];
        if (!from || !target || "heading" in from || "heading" in target) return at;
        return Math.min(target.start + (at - from.start), target.end - 1);
      };
      let next: number;
      if (e.key === "ArrowRight") next = at + 1;
      else if (e.key === "ArrowLeft") next = at - 1;
      else if (e.key === "ArrowDown") next = at < 0 ? 0 : vertical(1);
      else if (e.key === "ArrowUp") next = at < 0 ? 0 : vertical(-1);
      else return;
      e.preventDefault();
      next = Math.max(0, Math.min(items.length - 1, next));
      if (!items[next]) return;
      onOpen(items[next].id);
      virtual.scrollToIndex(rows.findIndex((r) => "start" in r && next >= r.start && next < r.end));
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [items, rows, openId, onOpen, onZoom, virtual]);

  const click = useCallback(
    (id: number, e: React.MouseEvent) => {
      if (e.ctrlKey || e.metaKey || e.shiftKey) onSelect(id, e.shiftKey);
      else onOpen(id);
    },
    [onSelect, onOpen],
  );

  return (
    <div
      className={["gallery", p.wholeImages && "whole", !p.captions && "bare"].filter(Boolean).join(" ")}
      ref={scroller}
      onScroll={(e) => void (p.atTop.current = e.currentTarget.scrollTop < 120)}
      onClick={(e) => {
        if (e.target === e.currentTarget || (e.target as HTMLElement).dataset.backdrop) onOpen(null);
      }}
    >
      {items.length === 0 && p.empty}
      <div style={{ height: virtual.getTotalSize(), position: "relative" }} data-backdrop>
        {width > 0 &&
          visible.map((v) => {
            const row = rows[v.index];
            if (!row) return null;
            const style = { transform: `translateY(${v.start}px)`, left: PAD, right: PAD };
            if ("heading" in row)
              return (
                <h2 key={`h${row.heading}`} className="section" style={style}>
                  {row.heading}
                </h2>
              );
            return (
              <div
                key={items[row.start]?.id ?? v.key}
                className={layout}
                style={{ ...style, gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`, gap: GAP }}
                data-backdrop
              >
                {items.slice(row.start, row.end).map((item) => (
                  <Card
                    key={item.id}
                    item={item}
                    list={layout === "list"}
                    open={item.id === openId}
                    selected={p.selected.has(item.id)}
                    onClick={click}
                    onZoom={onZoom}
                    onSelect={onSelect}
                  />
                ))}
              </div>
            );
          })}
      </div>
    </div>
  );
}

interface CardProps {
  item: Item;
  list: boolean;
  open: boolean;
  selected: boolean;
  onClick: (id: number, e: React.MouseEvent) => void;
  onZoom: (id: number) => void;
  onSelect: (id: number, range: boolean) => void;
}

const Card = memo(function Card({ item, list, open, selected, onClick, onZoom, onSelect }: CardProps) {
  const classes = ["card", open && "open", selected && "selected"].filter(Boolean).join(" ");
  return (
    <div className={classes}>
      <button
        className="hit"
        aria-label={item.filename}
        onClick={(e) => onClick(item.id, e)}
        onDoubleClick={() => onZoom(item.id)}
      >
        <Thumb item={item} />
        <span className="caption">
          <span className="name" title={item.filename}>
            {item.filename}
          </span>
          {list ? (
            <span className="snippet">
              {item.page && <b className="page-no">Page {item.page}</b>}
              {item.snippet ?? ""}
            </span>
          ) : (
            <span className="meta" title={item.snippet}>
              {item.page && <b className="page-no">Page {item.page}</b>}
              {item.snippet ?? briefDate(item.capturedAt)}
            </span>
          )}
        </span>
        {list && (
          <>
            <span className="meta col">{item.width ? `${item.width} × ${item.height}` : ""}</span>
            <span className="meta col">{bytes(item.fileSize)}</span>
            <span className="meta col wide">{briefDate(item.capturedAt)}</span>
          </>
        )}
      </button>
      {item.favorite && (
        <span className="starred" title="Favorite">
          <Icon name="star" size={15} filled />
        </span>
      )}
      <input
        type="checkbox"
        className="pick"
        checked={selected}
        aria-label={`Select ${item.filename}`}
        onClick={(e) => onSelect(item.id, e.shiftKey)}
        onChange={() => {}}
      />
    </div>
  );
});

/** Pictures fade in once loaded; one that was loaded already, such as from the cache, is shown at once. */
const showIfLoaded = (img: HTMLImageElement | null) => {
  if (img?.complete && img.naturalWidth) img.classList.add("ready");
};

export function Thumb({ item }: { item: Item }) {
  const [broken, setBroken] = useState(false);
  useEffect(() => setBroken(false), [item.id, item.status]);
  if (item.status === "pending") return <span className="thumb busy" />;
  if (broken)
    return (
      <span className="thumb broken" title="This image cannot be displayed">
        <Icon name="warning" size={22} />
      </span>
    );
  return (
    <span className="thumb">
      <img
        src={thumbUrl(item.id)}
        alt=""
        loading="lazy"
        decoding="async"
        draggable={false}
        ref={showIfLoaded}
        onLoad={(e) => e.currentTarget.classList.add("ready")}
        onError={() => setBroken(true)}
      />
      {(item.duration !== null || item.fileFormat === "gif" || item.fileFormat === "pdf") && (
        <b>
          {item.fileFormat === "gif" || item.fileFormat === "pdf" ? item.fileFormat.toUpperCase() : <Icon name="play" size={11} filled />}
          {item.duration !== null && clock(item.duration)}
        </b>
      )}
      {item.status === "failed" && (
        <i title="Processing failed">
          <Icon name="warning" size={14} />
        </i>
      )}
    </span>
  );
}
