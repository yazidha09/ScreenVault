import { type RefObject, useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  type Detail,
  type Fact,
  fullUrl,
  isPdf,
  isVideo,
  type Item,
  type Label,
  type LabelKind,
  type Labels,
  pageUrl,
  type Spot,
  pagesKept,
  pagesShown,
  thumbUrl,
} from "../api";
import { bytes, clock, longDate } from "../format";
import { attempt, toast } from "../overlays";
import { Icon, type IconName } from "./Icon";
import { Popover } from "./Popover";
import { createLabel } from "./Sidebar";

interface Props {
  item: Item;
  labels: Labels;
  onClose: () => void;
  onStep: (by: number) => void;
  onZoom: () => void;
  onDelete: (managed: boolean) => void;
  onRename: () => void;
  onFavorite: () => void;
  /** Absent for what cannot be drawn on. */
  onDraw?: () => void;
  /** Absent for what has no table to copy. */
  onTable?: () => void;
  onVault: () => void;
  onPhone: () => void;
  /** Absent for what cannot be trimmed. */
  onTrim?: () => void;
  onLabelsChanged: () => void;
}

/** Pins a screenshot to the screen, as after a capture. */
export async function pinItem(id: number) {
  if ((await attempt(api.pinItem(id).then(() => true))) === true) {
    toast("Pinned to the screen", { detail: "Click the pin to come back here. Drag it to move it, scroll to resize it, right-click to close it." });
  }
}

/** Copies a lighter copy of a screenshot, to paste into a chat or an e-mail. */
export async function copySmaller(id: number) {
  const r = await attempt(api.copySmaller(id));
  if (!r) return;
  if (r.bytes >= r.before) toast("Copied", { detail: `It is already light: ${bytes(r.bytes)}.` });
  else toast("Smaller copy copied", { detail: `${bytes(r.bytes)} instead of ${bytes(r.before)}, ${r.width} × ${r.height}. Paste it into a chat or an e-mail.` });
}

export function Preview({ item, labels, onClose, onStep, onZoom, onDelete, onRename, onFavorite, onDraw, onTable, onVault, onPhone, onTrim, onLabelsChanged }: Props) {
  const [detail, setDetail] = useState<Detail | null>(null);
  const [failed, setFailed] = useState(false);
  const id = item.id;
  const stageImage = useRef<HTMLImageElement>(null);

  const load = useCallback(async () => {
    try {
      const d = await api.detail(id);
      setDetail((old) => (old === null || old.id === id || d.id === id ? d : old));
    } catch {
      setDetail(null);
    }
  }, [id]);
  // Text and status arrive while processing, so reload when the item changes state.
  useEffect(() => void load(), [load, item.status, item.filename, labels]);
  useEffect(() => setFailed(false), [id]);
  const broken = useCallback(() => setFailed(true), []);

  const d = detail?.id === id ? detail : null;
  const action = (icon: IconName, title: string, run: () => void, disabled = false) => (
    <button className="icon" title={title} aria-label={title} onClick={run} disabled={disabled}>
      <Icon name={icon} />
    </button>
  );

  return (
    <aside className="preview" aria-label="Preview">
      <header>
        {action("left", "Previous", () => onStep(-1))}
        {action("right", "Next", () => onStep(1))}
        <span className="spacer" />
        <button
          className={item.favorite ? "icon on" : "icon"}
          title={item.favorite ? "Remove from favorites" : "Add to favorites"}
          aria-label="Favorite"
          aria-pressed={item.favorite}
          onClick={onFavorite}
        >
          <Icon name="star" filled={item.favorite} />
        </button>
        {onDraw && action("edit", "Draw or blur", onDraw, !d?.fileExists)}
        {action("copy", isVideo(item) ? "Copy video file" : isPdf(item) ? "Copy PDF file" : "Copy image", async () => {
          if ((await attempt(api.copyImage(id).then(() => true))) === true) {
            toast(isVideo(item) ? "Video copied" : isPdf(item) ? "PDF copied" : "Image copied");
          }
        }, !d?.fileExists)}
        {action("pin", "Pin to screen", () => void pinItem(id), !d?.fileExists)}
        <Popover label="More" button={<Icon name="more" />} className="icon">
          {(close) => (
            <div className="menu">
              {!isVideo(item) && !isPdf(item) && (
                <button disabled={!d?.fileExists} onClick={() => (close(), void copySmaller(id))}>
                  <Icon name="shrink" size={16} />
                  Copy smaller
                </button>
              )}
              {onTable && (
                <button disabled={!d?.fileExists} onClick={() => (close(), onTable())}>
                  <Icon name="table" size={16} />
                  Copy as table
                </button>
              )}
              {onTrim && (
                <button disabled={!d?.fileExists} onClick={() => (close(), onTrim())}>
                  <Icon name="scissors" size={16} />
                  Trim…
                </button>
              )}
              <button disabled={!d?.fileExists} onClick={() => (close(), onPhone())}>
                <Icon name="phone" size={16} />
                Send to your phone
              </button>
              <button disabled={!d?.fileExists} onClick={() => (close(), onVault())}>
                <Icon name="lock" size={16} />
                Move to the vault
              </button>
              <button disabled={!d?.fileExists} onClick={() => (close(), void attempt(api.openFile(id)))}>
                <Icon name="open" size={16} />
                Open in default app
              </button>
              <button disabled={!d?.fileExists} onClick={() => (close(), void attempt(api.reveal(id)))}>
                <Icon name="folder" size={16} />
                Show in folder
              </button>
            </div>
          )}
        </Popover>
        {action("trash", "Delete", () => onDelete(d?.managed ?? true))}
        {action("close", "Close preview", onClose)}
      </header>
      <div className="scroll">
        {isVideo(item) && !failed ? (
          <div className="stage">
            <video key={id} src={fullUrl(id)} poster={thumbUrl(id)} controls loop onError={() => setFailed(true)} />
          </div>
        ) : isPdf(item) && !failed && d?.fileExists !== false ? (
          <Pages key={id} item={item} onFailed={broken} />
        ) : (
        <button className="stage" onClick={onZoom} title="View full size" aria-label="View full size">
          {failed ? (
            <span className="missing">
              <Icon name="warning" size={26} />
              {d && !d.fileExists ? "The original file is missing" : "This image cannot be displayed"}
            </span>
          ) : (
            <img
              key={id}
              ref={stageImage}
              src={fullUrl(id)}
              alt={item.filename}
              style={{
                aspectRatio: item.width ? `${item.width} / ${item.height}` : undefined,
                backgroundImage: item.status === "pending" ? undefined : `url(${thumbUrl(id)})`,
              }}
              onError={() => setFailed(true)}
            />
          )}
          <LinkSpots id={id} image={stageImage} active={!failed && !!d?.facts.some((f) => f.kind === "link" && !f.fromCode)} />
        </button>
        )}

        <div className="title">
          <h2 className="selectable">{item.filename}</h2>
          {action("edit", "Rename", onRename)}
        </div>
        {d?.pageUrl && (
          <button className="go-there" title={d.pageUrl} onClick={() => void attempt(api.openLink(d.pageUrl!))}>
            <Icon name="open" size={15} />
            <span>Go there</span>
            <span className="host" translate="no">
              {siteOf(d.pageUrl)}
            </span>
          </button>
        )}

        {d?.error && (
          <div className="notice bad">
            <Icon name="warning" />
            <span>{d.error}</span>
            <button onClick={() => attempt(api.retry(id))}>Try again</button>
          </div>
        )}

        {d && d.facts.length > 0 && <Facts facts={d.facts} />}

        {d && (
          <>
            <LabelPicker kind="collection" all={labels.collections} chosen={d.collectionIds} id={id} onChanged={onLabelsChanged} />
            <LabelPicker kind="tag" all={labels.tags} chosen={d.tagIds} id={id} onChanged={onLabelsChanged} />
            <TextSection key={`${id}:${d.ocrText ?? ""}`} detail={d} onSaved={load} />
            <section>
              <h3>Details</h3>
              <dl className="selectable">
                <dt>Captured</dt>
                <dd>{longDate(d.capturedAt)}</dd>
                <dt>Added</dt>
                <dd>{longDate(d.importedAt)}</dd>
                {d.width > 0 && (
                  <>
                    <dt>Dimensions</dt>
                    <dd>
                      {d.width} × {d.height}
                    </dd>
                  </>
                )}
                {d.duration !== null && (
                  <>
                    <dt>Length</dt>
                    <dd>{clock(d.duration)}</dd>
                  </>
                )}
                <dt>Size</dt>
                <dd>
                  {bytes(d.fileSize)} {d.fileFormat.toUpperCase()}
                </dd>
                {d.windowTitle && (
                  <>
                    <dt>Window</dt>
                    <dd className="path">{d.windowTitle}</dd>
                  </>
                )}
                <dt>Location</dt>
                <dd className="path">{d.filePath}</dd>
              </dl>
            </section>
          </>
        )}
      </div>
    </aside>
  );
}

/** The pages of a PDF, one at a time, starting with the one a search found. */
function Pages({ item, onFailed }: { item: Item; onFailed: () => void }) {
  const [page, setPage] = useState(item.page ?? 1);
  const [pages, setPages] = useState<number | null>(null);
  useEffect(() => setPage(item.page ?? 1), [item.page]);
  useEffect(() => {
    let live = true;
    api.pdfPages(item.id).then(
      (n) => live && setPages(n),
      () => live && onFailed(),
    );
    return () => void (live = false);
  }, [item.id, onFailed]);
  const go = (to: number) => setPage(Math.max(1, pages ? Math.min(pages, to) : to));
  return (
    <div className="stage pdf">
      <img
        key={page}
        src={pageUrl(item.id, page)}
        alt={`Page ${page}`}
        style={page === 1 && item.width ? { aspectRatio: `${item.width} / ${item.height}`, backgroundImage: `url(${thumbUrl(item.id)})` } : undefined}
        onError={onFailed}
      />
      <div className="pages">
        <button className="icon" title="Previous page" aria-label="Previous page" disabled={page <= 1} onClick={() => go(page - 1)}>
          <Icon name="left" size={16} />
        </button>
        <span>{pages ? `Page ${page} of ${pages}` : `Page ${page}`}</span>
        <button className="icon" title="Next page" aria-label="Next page" disabled={pages === null || page >= pages} onClick={() => go(page + 1)}>
          <Icon name="right" size={16} />
        </button>
        <span className="spacer" />
        <button onClick={() => void attempt(api.openFile(item.id))}>
          <Icon name="open" size={15} />
          Open in PDF reader
        </button>
      </div>
    </div>
  );
}

const FACT_ICONS: Record<Fact["kind"], IconName> = { link: "link", email: "mail", phone: "phone", wifi: "wifi", text: "code" };
const FACT_ACTIONS: Partial<Record<Fact["kind"], string>> = { link: "Open", email: "Write", phone: "Call" };

/** Links, addresses, numbers and QR codes found in the picture. */
function Facts({ facts }: { facts: Fact[] }) {
  const [all, setAll] = useState(false);
  const shown = all ? facts : facts.slice(0, 5);
  return (
    <section>
      <h3>Found in this picture</h3>
      <ul className="facts">
        {shown.map((f) => {
          const what = FACT_ACTIONS[f.kind];
          const copied = f.kind === "wifi" ? "Password copied" : "Copied";
          return (
            <li key={f.kind + f.value}>
              <Icon name={f.fromCode && f.kind === "link" ? "code" : FACT_ICONS[f.kind]} size={16} />
              <span className="selectable" title={f.fromCode ? "From a QR code" : undefined}>
                {f.label !== null ? `${f.label}: ${f.value || "no password"}` : f.value}
              </span>
              {what && <button onClick={() => void attempt(api.openFact(f))}>{what}</button>}
              <button
                className="icon"
                title={f.kind === "wifi" ? "Copy password" : "Copy"}
                aria-label="Copy"
                onClick={async () => {
                  if ((await attempt(api.copyText(f.value).then(() => true))) === true) toast(copied);
                }}
              >
                <Icon name="copy" size={15} />
              </button>
            </li>
          );
        })}
      </ul>
      {facts.length > 5 && (
        <button className="quiet" onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `Show ${facts.length - 5} more`}
        </button>
      )}
    </section>
  );
}

function TextSection({ detail, onSaved }: { detail: Detail; onSaved: () => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  const text = detail.ocrText === null ? null : pagesShown(detail.ocrText);
  const pdf = detail.fileFormat === "pdf";
  const reading = detail.status === "pending" || detail.status === "ocr";
  return (
    <section>
      <header>
        <h3>{pdf ? "Text in PDF" : "Text in image"}</h3>
        {draft === null && (
          <>
            {text && (
              <button
                className="quiet"
                onClick={async () => {
                  if ((await attempt(api.copyText(text).then(() => true))) === true) toast("Text copied");
                }}
              >
                <Icon name="copy" size={15} />
                Copy
              </button>
            )}
            {!reading && (
              <button className="quiet" onClick={() => setDraft(text ?? "")}>
                <Icon name="edit" size={15} />
                Edit
              </button>
            )}
          </>
        )}
      </header>
      {draft !== null ? (
        <>
          <textarea value={draft} onChange={(e) => setDraft(e.target.value)} aria-label="Text in image" autoFocus rows={8} />
          <div className="buttons">
            <button onClick={() => setDraft(null)}>Cancel</button>
            <button
              className="primary"
              onClick={async () => {
                await attempt(api.setText(detail.id, pagesKept(draft)));
                setDraft(null);
                onSaved();
              }}
            >
              Save
            </button>
          </div>
        </>
      ) : text ? (
        <pre className="selectable">{text}</pre>
      ) : (
        <p className="hint">
          {reading
            ? pdf
              ? "Reading every page…"
              : "Reading text…"
            : text === ""
              ? pdf
                ? "No text found in this PDF."
                : "No text found in this image."
              : "Text has not been read for this image."}
        </p>
      )}
    </section>
  );
}

interface PickerProps {
  kind: LabelKind;
  all: Label[];
  chosen: number[];
  id: number;
  onChanged: () => void;
}

function LabelPicker({ kind, all, chosen, id, onChanged }: PickerProps) {
  const assign = async (label: number, on: boolean) => {
    await attempt(api.assignLabel(kind, label, [id], on));
    onChanged();
  };
  const on = all.filter((l) => chosen.includes(l.id));
  const off = all.filter((l) => !chosen.includes(l.id));
  return (
    <section>
      <h3>{kind === "collection" ? "Collections" : "Tags"}</h3>
      <div className="chips">
        {on.map((l) => (
          <button key={l.id} className="chip" translate="no" title={`Remove from ${l.name}`} onClick={() => assign(l.id, false)}>
            {l.name}
            <Icon name="close" size={12} />
          </button>
        ))}
        <select
          className="chip add"
          value=""
          aria-label={`Add ${kind}`}
          onChange={async (e) => {
            const value = e.target.value;
            const label = value === "new" ? await createLabel(kind) : Number(value);
            if (label) await assign(label, true);
          }}
        >
          <option value="" disabled hidden>
            + Add
          </option>
          {off.map((l) => (
            <option key={l.id} value={l.id} translate="no">
              {l.name}
            </option>
          ))}
          <option value="new">{`New ${kind}…`}</option>
        </select>
      </div>
    </section>
  );
}

/** Full-window viewer. Wheel zooms around the pointer, dragging pans. */
/** "github.com" for "https://www.github.com/x". */
const siteOf = (url: string) => {
  try {
    return new URL(url).host.replace(/^www\./, "");
  } catch {
    return url;
  }
};

/** The links in a picture, clickable right where they are. Read from the picture when it is shown. */
function LinkSpots({ id, image, active }: { id: number; image: RefObject<HTMLImageElement | null>; active: boolean }) {
  const [spots, setSpots] = useState<Spot[]>([]);
  const [box, setBox] = useState<{ left: number; top: number; width: number; height: number } | null>(null);
  useEffect(() => {
    setSpots([]);
    if (!active) return;
    let live = true;
    api.linkSpots(id).then(
      (s) => live && setSpots(s),
      () => {},
    );
    return () => void (live = false);
  }, [id, active]);
  useEffect(() => {
    const img = image.current;
    if (!img || !spots.length) return;
    const measure = () => setBox({ left: img.offsetLeft, top: img.offsetTop, width: img.offsetWidth, height: img.offsetHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(img);
    img.addEventListener("load", measure);
    return () => {
      observer.disconnect();
      img.removeEventListener("load", measure);
    };
  }, [image, spots]);
  if (!active || !spots.length || !box) return null;
  const stop = (e: { stopPropagation: () => void }) => e.stopPropagation();
  return (
    <span className="spots" style={box}>
      {spots.map((s, i) => (
        <span
          key={i}
          role="link"
          className="spot"
          title={s.url}
          style={{ left: `${s.x * 100}%`, top: `${s.y * 100}%`, width: `${s.w * 100}%`, height: `${s.h * 100}%` }}
          onPointerDown={stop}
          onPointerUp={stop}
          onClick={(e) => {
            e.stopPropagation();
            void attempt(api.openLink(s.url));
          }}
        />
      ))}
    </span>
  );
}

export function Lightbox({ item, onClose, onStep }: { item: Item; onClose: () => void; onStep: (by: number) => void }) {
  const [view, setView] = useState({ scale: 1, x: 0, y: 0 });
  const image = useRef<HTMLImageElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const moved = useRef(false);
  useEffect(() => setView({ scale: 1, x: 0, y: 0 }), [item.id]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Enter") onClose();
      else if (e.key === "ArrowRight") onStep(1);
      else if (e.key === "ArrowLeft") onStep(-1);
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    addEventListener("keydown", key, true);
    return () => removeEventListener("keydown", key, true);
  }, [onClose, onStep]);
  return (
    <div
      className="lightbox"
      ref={box}
      onWheel={(e) => {
        const r = box.current!.getBoundingClientRect();
        const px = e.clientX - r.width / 2;
        const py = e.clientY - r.height / 2;
        const factor = Math.exp(-e.deltaY / 400);
        setView((v) => {
          const scale = Math.min(12, Math.max(1, v.scale * factor));
          const k = scale / v.scale;
          return scale === 1 ? { scale, x: 0, y: 0 } : { scale, x: px - (px - v.x) * k, y: py - (py - v.y) * k };
        });
      }}
      onPointerDown={(e) => {
        if ((e.target as HTMLElement).closest("button, video")) return;
        drag.current = { x: e.clientX, y: e.clientY };
        moved.current = false;
        e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        const from = drag.current;
        if (!from) return;
        const [dx, dy] = [e.clientX - from.x, e.clientY - from.y];
        if (!moved.current && Math.hypot(dx, dy) < 4) return;
        moved.current = true;
        drag.current = { x: e.clientX, y: e.clientY };
        setView((v) => (v.scale === 1 ? v : { ...v, x: v.x + dx, y: v.y + dy }));
      }}
      onPointerUp={() => {
        if (drag.current && !moved.current && view.scale === 1) onClose();
        drag.current = null;
      }}
    >
      {isVideo(item) ? (
        <video key={item.id} src={fullUrl(item.id)} poster={thumbUrl(item.id)} controls autoPlay loop />
      ) : (
        <img
          ref={image}
          src={fullUrl(item.id)}
          alt={item.filename}
          draggable={false}
          style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})` }}
        />
      )}
      {/* Only while not zoomed: the links stay where the picture was. */}
      <LinkSpots id={item.id} image={image} active={!isVideo(item) && !isPdf(item) && view.scale === 1 && view.x === 0 && view.y === 0} />
      <button className="icon prev" onClick={() => onStep(-1)} aria-label="Previous">
        <Icon name="left" size={24} />
      </button>
      <button className="icon next" onClick={() => onStep(1)} aria-label="Next">
        <Icon name="right" size={24} />
      </button>
      <button className="icon shut" onClick={onClose} aria-label="Close">
        <Icon name="close" size={22} />
      </button>
    </div>
  );
}
