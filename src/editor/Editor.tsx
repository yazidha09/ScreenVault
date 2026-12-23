import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type DraftInfo, draftUrl, type PrivateSpot, type SettingsView } from "../api";
import { Icon, type IconName } from "../components/Icon";
import { attempt, toast } from "../overlays";
import { t } from "../i18n";
import { applyView } from "../useSettings";
import { BACKGROUNDS, type Frame, frameOf, framed, rememberedFrame } from "./frame";
import {
  areaOf,
  between,
  blurred,
  clearBlurs,
  Drawn,
  flatten,
  FONT,
  fontSize,
  isArea,
  isSpan,
  isSpeck,
  type Label,
  LINE_HEIGHT,
  moved,
  type Rect,
  type Shape,
  type Span,
  strokeWidth,
  type Tool,
} from "./shapes";

const TOOLS: [Tool, IconName, string, string][] = [
  ["select", "pointer", "Select and move", "V"],
  ["arrow", "arrow", "Arrow", "A"],
  ["box", "box", "Box", "R"],
  ["oval", "oval", "Oval", "O"],
  ["line", "line", "Line", "L"],
  ["pen", "edit", "Pen", "P"],
  ["marker", "marker", "Highlighter", "H"],
  ["text", "text", "Text", "T"],
  ["step", "step", "Numbers", "N"],
  ["blur", "blur", "Blur", "B"],
  ["crop", "crop", "Crop", "C"],
];
const COLORS = ["#ff3b30", "#ff9500", "#ffd60a", "#34c759", "#0a84ff", "#bf5af2", "#ffffff", "#101114"];
const SIZES = ["Small", "Medium", "Large"];
const MARGIN = 24;

/** Everything that undo goes back and forth in. */
interface Doc {
  shapes: Shape[];
  crop: Rect | null;
}
const EMPTY: Doc = { shapes: [], crop: null };

type Point = [number, number];
type Drag =
  | { what: "draw"; from: Point }
  | { what: "crop"; from: Point }
  | { what: "move"; from: Point; shape: Shape }
  | { what: "resize"; shape: Span; corner: number };

const remembered = (): { tool: Tool; color: string; size: number; fill: boolean } => {
  try {
    return { tool: "arrow", color: COLORS[0], size: 1, fill: false, ...JSON.parse(localStorage.editor ?? "{}") };
  } catch {
    return { tool: "arrow", color: COLORS[0], size: 1, fill: false };
  }
};

let nextId = 1;

/** Waits for pictures to draw on, one after the other. */
export function EditorWindow() {
  const [draft, setDraft] = useState<DraftInfo | null>(null);
  useEffect(() => {
    const load = () => void attempt(api.editorDraft()).then((d) => d !== undefined && setDraft(d));
    load();
    void api.settings().then((v) => applyView(v));
    const subscriptions = [
      listen("editor-open", load),
      listen<SettingsView>("settings-changed", (e) => applyView(e.payload)),
    ];
    return () => subscriptions.forEach((s) => void s.then((off) => off()));
  }, []);
  return draft ? <Editor key={draft.number} draft={draft} onDone={() => setDraft(null)} /> : null;
}

function Editor({ draft, onDone }: { draft: DraftInfo; onDone: () => void }) {
  const [style, setStyle] = useState(remembered);
  const { tool, color, size, fill } = style;
  const [history, setHistory] = useState<{ list: Doc[]; at: number }>({ list: [EMPTY], at: 0 });
  const doc = history.list[history.at];
  /** The shape being drawn, moved or resized; it replaces the one with the same id. */
  const [live, setLive] = useState<Shape | null>(null);
  const [cropping, setCropping] = useState<Rect | null>(null);
  const [chosen, setChosen] = useState<number | null>(null);
  const [writing, setWriting] = useState<Label | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [room, setRoom] = useState({ w: 0, h: 0 });
  /** Relative to the size at which the picture fits; null until the user zooms. */
  const [zoom, setZoom] = useState<number | null>(null);
  const picture = useRef<HTMLImageElement>(null);
  const [loaded, setLoaded] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const svg = useRef<SVGSVGElement>(null);
  const drawings = useRef<SVGGElement>(null);
  const drag = useRef<Drag | null>(null);

  const area: Rect = doc.crop ?? { x: 0, y: 0, w: draft.width, h: draft.height };
  // Lines and letters have the same apparent size on every screen and on very wide pictures.
  const unit = Math.max(devicePixelRatio, draft.width / 1600);
  /** "Make it pretty": a background around the picture. */
  const [framing, setFraming] = useState(false);
  const [frame, setFrame] = useState<Frame>(rememberedFrame);
  const backdrop = framing ? frameOf(frame, area) : null;
  const [finding, setFinding] = useState(false);
  const changed = history.at > 0 || framing;

  useEffect(() => void (localStorage.editor = JSON.stringify(style)), [style]);
  useEffect(() => void (localStorage.editorFrame = JSON.stringify(frame)), [frame]);
  useEffect(() => clearBlurs, []);

  useLayoutEffect(() => {
    const el = stage.current!;
    const measure = () => setRoom({ w: el.clientWidth - 2 * MARGIN, h: el.clientHeight - 2 * MARGIN });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  // Never larger than it was on screen. Long pictures fill the width and scroll.
  const actual = 1 / devicePixelRatio;
  // With a background, the picture and the space around it have to fit.
  const outer = backdrop ? { w: area.w + 2 * backdrop.pad, h: area.h + 2 * backdrop.pad } : area;
  const across = room.w / outer.w;
  const fitted = Math.min(actual, outer.h > outer.w * 2.2 ? across : Math.min(across, room.h / outer.h));
  const scale = Math.max(0.02, zoom ?? fitted);

  const put = useCallback((next: Doc) => {
    setHistory((h) => {
      const list = [...h.list.slice(0, h.at + 1), next].slice(-100);
      return { list, at: list.length - 1 };
    });
  }, []);
  const replace = (s: Shape) => put({ ...doc, shapes: doc.shapes.map((x) => (x.id === s.id ? s : x)) });
  const step = (by: number) => {
    setWriting(null);
    setLive(null);
    setHistory((h) => ({ ...h, at: Math.min(h.list.length - 1, Math.max(0, h.at + by)) }));
  };

  const shown = useMemo(() => {
    const list = live && !doc.shapes.some((s) => s.id === live.id) ? [...doc.shapes, live] : doc.shapes;
    return list.map((s) => (s.id === live?.id ? live : s)).filter((s) => s.id !== writing?.id);
  }, [doc.shapes, live, writing?.id]);
  const selected = shown.find((s) => s.id === chosen);

  const pick = (t: Tool) => {
    commitText();
    setStyle((s) => ({ ...s, tool: t }));
    if (t !== "select") setChosen(null);
  };
  const restyle = (change: Partial<Pick<Shape, "color" | "size">> & { fill?: boolean }) => {
    setStyle((s) => ({ ...s, ...change }));
    if (writing) setWriting({ ...writing, ...change });
    const s = doc.shapes.find((x) => x.id === chosen);
    if (s && Object.entries(change).some(([k, v]) => s[k as keyof Shape] !== v)) replace({ ...s, ...change } as Shape);
  };

  // ---- text

  const commitText = () => {
    if (!writing) return;
    setWriting(null);
    const text = writing.text.replace(/\s+$/, "");
    const before = doc.shapes.find((s) => s.id === writing.id);
    if (!text) {
      if (before) put({ ...doc, shapes: doc.shapes.filter((s) => s.id !== writing.id) });
      return;
    }
    const done = { ...writing, text };
    if (before) replace(done);
    else put({ ...doc, shapes: [...doc.shapes, done] });
    setChosen(done.id);
  };

  // ---- pointer

  const at = (e: { clientX: number; clientY: number }): Point => {
    const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(svg.current!.getScreenCTM()!.inverse());
    return [p.x, p.y];
  };
  const inside = ([x, y]: Point): Point => [
    Math.min(area.x + area.w, Math.max(area.x, x)),
    Math.min(area.y + area.h, Math.max(area.y, y)),
  ];

  const onDown = (e: React.PointerEvent) => {
    if (e.button !== 0 || busy) return;
    const target = e.target as Element;
    const p = at(e);
    const id = Number(target.closest("[data-id]")?.getAttribute("data-id") ?? NaN);
    const hit = doc.shapes.find((s) => s.id === id);
    if (writing) {
      commitText();
      return;
    }
    e.currentTarget.setPointerCapture(e.pointerId);
    const corner = target.getAttribute("data-corner");
    if (corner !== null && selected && isSpan(selected)) {
      drag.current = { what: "resize", shape: selected, corner: Number(corner) };
      return;
    }
    if (tool === "select") {
      setChosen(hit?.id ?? null);
      if (hit) drag.current = { what: "move", from: p, shape: hit };
      return;
    }
    setChosen(null);
    const base = { id: nextId++, color, size };
    if (tool === "crop") drag.current = { what: "crop", from: inside(p) };
    else if (tool === "text") {
      e.preventDefault(); // or the text field would lose the focus again
      const font = fontSize(base, unit);
      setWriting({ ...base, kind: "text", x: p[0], y: p[1] - font * 0.7, text: "" });
    } else if (tool === "step") {
      const last = Math.max(0, ...doc.shapes.map((s) => (s.kind === "step" ? Number((s as Label).text) : 0)));
      const shape: Label = { ...base, kind: "step", x: p[0], y: p[1], text: String(last + 1) };
      put({ ...doc, shapes: [...doc.shapes, shape] });
    } else if (tool === "pen" || tool === "marker") {
      drag.current = { what: "draw", from: p };
      setLive({ ...base, kind: tool, points: [p] });
    } else {
      const from = tool === "blur" ? inside(p) : p;
      drag.current = { what: "draw", from };
      const filled = (tool === "box" || tool === "oval") && fill;
      setLive({ ...base, kind: tool, x1: from[0], y1: from[1], x2: from[0], y2: from[1], fill: filled });
    }
  };

  /** With Shift: squares, circles, and lines in steps of 45 degrees. */
  const straight = (kind: Shape["kind"], from: Point, to: Point): Point => {
    const [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    if (kind === "box" || kind === "oval" || kind === "blur") {
      const side = Math.max(Math.abs(dx), Math.abs(dy));
      return [from[0] + Math.sign(dx || 1) * side, from[1] + Math.sign(dy || 1) * side];
    }
    const angle = (Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * Math.PI) / 4;
    const length = dx * Math.cos(angle) + dy * Math.sin(angle);
    return [from[0] + Math.cos(angle) * length, from[1] + Math.sin(angle) * length];
  };

  const onMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    let p = at(e);
    if (d.what === "crop") return setCropping(between(d.from, inside(p)));
    if (d.what === "move") return setLive(moved(d.shape, p[0] - d.from[0], p[1] - d.from[1]));
    if (d.what === "resize") {
      const s = { ...d.shape };
      // Corners of areas are numbered clockwise; lines have only their two ends.
      const right = isArea(s) ? d.corner === 1 || d.corner === 2 : d.corner === 1;
      const low = isArea(s) ? d.corner >= 2 : d.corner === 1;
      const fixed: Point = [right ? s.x1 : s.x2, low ? s.y1 : s.y2];
      if (e.shiftKey) p = straight(s.kind, fixed, p);
      if (right) s.x2 = p[0];
      else s.x1 = p[0];
      if (low) s.y2 = p[1];
      else s.y1 = p[1];
      return setLive(s);
    }
    setLive((s) => {
      if (!s) return s;
      if ("points" in s) {
        // Every position since the last event, so that quick strokes stay round.
        const list = (e.nativeEvent.getCoalescedEvents?.() ?? []).map(at);
        return { ...s, points: [...s.points, ...(list.length ? list : [p])] };
      }
      if (!isSpan(s)) return s;
      const to = e.shiftKey ? straight(s.kind, d.from, p) : p;
      const [x2, y2] = s.kind === "blur" ? inside(to) : to;
      return { ...s, x2, y2 };
    });
  };

  const onUp = () => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (d.what === "crop") {
      setCropping(null);
      if (!cropping) return;
      const x = Math.round(cropping.x);
      const y = Math.round(cropping.y);
      const next = { x, y, w: Math.round(cropping.x + cropping.w) - x, h: Math.round(cropping.y + cropping.h) - y };
      if (next.w >= 8 && next.h >= 8) {
        put({ ...doc, crop: next });
        setZoom(null);
      }
      return;
    }
    setLive(null);
    if (!live) return;
    if (d.what !== "draw") {
      if (live !== d.shape) replace(isSpan(live) && isArea(live) ? upright(live) : live);
      return;
    }
    if (isSpeck(live, unit)) return;
    const done = isSpan(live) && isArea(live) ? upright(live) : live;
    put({ ...doc, shapes: [...doc.shapes, done] });
    if (!("points" in done)) setChosen(done.id); // strokes usually come in groups
  };

  // ---- finishing

  const result = async () => {
    const flat = await flatten(picture.current!, doc.shapes, drawings.current!, area, unit);
    return backdrop ? framed(flat, frame, backdrop) : flat;
  };

  /** Blurs e-mail addresses, phone numbers and the like, as one step that can be undone. */
  const hidePrivate = async () => {
    if (finding || !loaded || busy) return;
    commitText();
    setFinding(true);
    try {
      const spots = await api.editorPrivate();
      const within = (s: PrivateSpot) =>
        s.x + s.w > area.x && s.x < area.x + area.w && s.y + s.h > area.y && s.y < area.y + area.h;
      const covered = (s: PrivateSpot) =>
        doc.shapes.some((b) => {
          if (b.kind !== "blur") return false;
          const a = areaOf(b as Span);
          return a.x <= s.x + 2 && a.y <= s.y + 2 && a.x + a.w >= s.x + s.w - 2 && a.y + a.h >= s.y + s.h - 2;
        });
      const found = spots.filter(within);
      const fresh = found.filter((s) => !covered(s));
      if (!fresh.length) {
        toast(found.length ? "Everything found is blurred already" : "Nothing private found", {
          detail: "Look over the picture yourself: text that could not be read is not found. Press B to blur more.",
        });
      } else {
        const clamp = (v: number, most: number) => Math.min(most, Math.max(0, v));
        const blurs: Span[] = fresh.map((s) => ({
          id: nextId++,
          kind: "blur",
          color,
          size: 1,
          x1: clamp(s.x, draft.width),
          y1: clamp(s.y, draft.height),
          x2: clamp(s.x + s.w, draft.width),
          y2: clamp(s.y + s.h, draft.height),
        }));
        put({ ...doc, shapes: [...doc.shapes, ...blurs] });
        setChosen(null);
        toast(`Blurred ${listOf(fresh)}`, {
          detail: "Check the picture before saving: text that could not be read is not found. Ctrl Z brings it back.",
        });
      }
    } catch (e) {
      toast(String(e), { bad: true });
    }
    setFinding(false);
  };
  const finish = async (what: "save" | "copy") => {
    if (busy || !loaded) return;
    if (writing) {
      commitText();
      requestAnimationFrame(() => void latest.current.finish(what)); // once the text is part of the picture
      return;
    }
    setBusy(true);
    try {
      if (what === "copy") {
        await api.editorCopy(await result());
        toast("Image copied");
      } else if (!changed && !draft.fresh) {
        await api.editorClose(false);
        onDone();
      } else {
        await api.editorSave(await result());
        onDone();
      }
    } catch (e) {
      toast(String(e), { bad: true });
    }
    setBusy(false);
  };
  const leave = async (keep: boolean) => {
    await attempt(api.editorClose(keep));
    onDone();
  };
  const askToLeave = () => {
    if (draft.fresh || changed) setAsking(true);
    else void leave(false);
  };

  // ---- keys and window events

  const remove = () => {
    if (chosen === null) return;
    put({ ...doc, shapes: doc.shapes.filter((s) => s.id !== chosen) });
    setChosen(null);
  };
  const onKey = (e: KeyboardEvent) => {
    if (asking || (e.target as HTMLElement).closest("textarea, dialog")) return;
    const ctrl = e.ctrlKey || e.metaKey;
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    const letter = /^Key([A-Z])$/.exec(e.code)?.[1];
    const found = !ctrl && !e.altKey && TOOLS.find((t) => t[3] === key.toUpperCase() || (key > "z" && t[3] === letter));
    const arrows: Record<string, Point> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    if (ctrl && key === "z") step(e.shiftKey ? 1 : -1);
    else if (ctrl && key === "y") step(1);
    else if (ctrl && key === "s") void finish("save");
    else if (ctrl && key === "c") void finish("copy");
    else if (ctrl && key === "0") setZoom(null);
    else if (key === "Enter" && !(e.target as HTMLElement).closest("button")) void finish("save");
    else if (key === "Delete" || key === "Backspace") remove();
    else if (key === "Escape") {
      if (drag.current) {
        drag.current = null;
        setLive(null);
        setCropping(null);
      } else if (chosen !== null) setChosen(null);
      else askToLeave();
    } else if (arrows[key] && selected) {
      const by = e.shiftKey ? 10 : 1;
      replace(moved(selected, arrows[key][0] * by, arrows[key][1] * by));
    } else if (found) pick(found[0]);
    else return;
    e.preventDefault();
  };
  const latest = useRef({ onKey, askToLeave, finish });
  latest.current = { onKey, askToLeave, finish };
  useEffect(() => {
    const key = (e: KeyboardEvent) => latest.current.onKey(e);
    addEventListener("keydown", key);
    const close = listen("editor-close", () => latest.current.askToLeave());
    return () => {
      removeEventListener("keydown", key);
      void close.then((off) => off());
    };
  }, []);

  const zoomTo = useRef((_: number, __?: { x: number; y: number }) => {});
  zoomTo.current = (next, pointer) => {
    const el = stage.current!;
    const r = el.getBoundingClientRect();
    const [px, py] = pointer ? [pointer.x - r.left, pointer.y - r.top] : [r.width / 2, r.height / 2];
    const limited = Math.min(8 * actual, Math.max(Math.min(fitted, 0.1), next));
    const k = limited / scale;
    const [left, top] = [(el.scrollLeft + px) * k - px, (el.scrollTop + py) * k - py];
    setZoom(Math.abs(limited - fitted) < 0.001 ? null : limited);
    requestAnimationFrame(() => el.scrollTo(left, top));
  };
  useEffect(() => {
    const el = stage.current!;
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      zoomTo.current(latestScale.current * Math.exp(-e.deltaY / 500), e);
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, []);
  const latestScale = useRef(scale);
  latestScale.current = scale;

  // ---- render

  const view = `${area.x} ${area.y} ${area.w} ${area.h}`;
  const shades = cropping && [
    { x: area.x, y: area.y, w: area.w, h: cropping.y - area.y },
    { x: area.x, y: cropping.y + cropping.h, w: area.w, h: area.y + area.h - cropping.y - cropping.h },
    { x: area.x, y: cropping.y, w: cropping.x - area.x, h: cropping.h },
    { x: cropping.x + cropping.w, y: cropping.y, w: area.x + area.w - cropping.x - cropping.w, h: cropping.h },
  ];
  return (
    <div className="editor">
      <header>
        <div className="tools" role="toolbar" aria-label="Tools">
          {TOOLS.map(([id, icon, name, key]) => (
            <button key={id} className="icon" aria-pressed={tool === id} aria-label={name} title={`${name} (${key})`} onClick={() => pick(id)}>
              <Icon name={icon} size={20} />
            </button>
          ))}
        </div>
        <span className="divider" />
        <div className="swatches" role="group" aria-label="Color">
          {COLORS.map((c) => (
            <button key={c} style={{ background: c }} aria-label={c} aria-pressed={color === c} onClick={() => restyle({ color: c })} />
          ))}
          <label title="Any color" className={COLORS.includes(color) ? "any" : "any on"}>
            <input type="color" value={color} aria-label="Any color" onChange={(e) => restyle({ color: e.target.value })} />
          </label>
        </div>
        <span className="divider" />
        <div className="segmented" role="group" aria-label="Size">
          {SIZES.map((name, i) => (
            <button key={name} aria-pressed={size === i} aria-label={name} title={name} onClick={() => restyle({ size: i })}>
              <i style={{ width: 5 + i * 4, height: 5 + i * 4 }} />
            </button>
          ))}
        </div>
        {(tool === "box" || tool === "oval" || selected?.kind === "box" || selected?.kind === "oval") && (
          <label className="check" title="A filled box hides what is below it completely">
            <input type="checkbox" checked={selected && isSpan(selected) ? !!selected.fill : fill} onChange={(e) => restyle({ fill: e.target.checked })} />
            <span>Fill</span>
          </label>
        )}
        <span className="spacer" />
        <button className="icon" title="Undo (Ctrl Z)" aria-label="Undo" disabled={!changed} onClick={() => step(-1)}>
          <Icon name="undo" />
        </button>
        <button className="icon" title="Redo (Ctrl Y)" aria-label="Redo" disabled={history.at === history.list.length - 1} onClick={() => step(1)}>
          <Icon name="redo" />
        </button>
      </header>
      {framing && backdrop && <FrameBar frame={frame} onFrame={setFrame} />}
      <div className="canvas" ref={stage}>
        <div
          className={backdrop ? "backdrop" : "plain"}
          style={backdrop ? { padding: backdrop.pad * scale, background: `linear-gradient(135deg, ${backdrop.colors[0]}, ${backdrop.colors[1]})` } : undefined}
        >
          <div
            className="sheet"
            style={{
              width: area.w * scale,
              height: area.h * scale,
              ...(backdrop && {
                borderRadius: backdrop.radius * scale,
                boxShadow: frame.shadow ? `0 ${backdrop.pad * 0.12 * scale}px ${backdrop.pad * 0.45 * scale}px rgba(0,0,0,0.35)` : "none",
              }),
            }}
          >
            <img
              ref={picture}
              crossOrigin="anonymous"
              src={draftUrl(draft.number)}
              alt=""
              draggable={false}
              style={{
                width: draft.width * scale,
                height: draft.height * scale,
                left: -area.x * scale,
                top: -area.y * scale,
                imageRendering: scale * devicePixelRatio > 2 ? "pixelated" : undefined,
              }}
              onLoad={() => {
                setLoaded(true);
                void api.editorReady();
              }}
              onError={() => {
                void api.editorReady();
                toast("The picture could not be loaded. Close the editor to save it as it is.", { bad: true });
              }}
            />
            <svg
              ref={svg}
              viewBox={view}
              className={tool}
              onPointerDown={onDown}
              onPointerMove={onMove}
              onPointerUp={onUp}
              onPointerCancel={onUp}
              onDoubleClick={(e) => {
                const id = Number((e.target as Element).closest("[data-id]")?.getAttribute("data-id") ?? NaN);
                const s = doc.shapes.find((x) => x.id === id);
                if (s?.kind === "text" && tool === "select") setWriting(s as Label);
              }}
            >
              {loaded &&
                shown.map((s) => {
                  if (s.kind !== "blur") return null;
                  const cells = blurred(picture.current!, s as Span, unit);
                  const a = areaOf(s as Span);
                  return (
                    cells && (
                      <image key={s.id} data-id={s.id} href={cells.toDataURL()} x={a.x} y={a.y} width={a.w} height={a.h} preserveAspectRatio="none" />
                    )
                  );
                })}
              <g ref={drawings}>
                {shown.map((s) => (
                  <g key={s.id} data-id={s.id}>
                    <Drawn shape={s} unit={unit} />
                  </g>
                ))}
              </g>
              {tool === "select" &&
                shown.map((s) =>
                  // Thin lines are hard to hit, so there is a wider one over each that cannot be seen.
                  isSpan(s) && !isArea(s) ? (
                    <line key={s.id} data-id={s.id} x1={s.x1} y1={s.y1} x2={s.x2} y2={s.y2} stroke="transparent" strokeWidth={strokeWidth(s, unit) + 14 / scale} />
                  ) : isSpan(s) && !s.fill && s.kind !== "blur" ? (
                    <rect key={s.id} data-id={s.id} {...box(areaOf(s))} fill="none" pointerEvents="stroke" stroke="transparent" strokeWidth={strokeWidth(s, unit) + 14 / scale} />
                  ) : null,
                )}
              {selected && !writing && <Selection shape={selected} scale={scale} />}
              {shades?.map((r, i) => <rect key={i} {...box(r)} fill="#000a" />)}
              {cropping && <rect {...box(cropping)} fill="none" stroke="#fff" strokeWidth={1.5 / scale} />}
            </svg>
            {writing && (
              <textarea
                key={writing.id}
                autoFocus
                value={writing.text}
                aria-label="Text"
                spellCheck={false}
                rows={writing.text.split("\n").length}
                style={{
                  left: (writing.x - area.x) * scale,
                  top: (writing.y - area.y) * scale,
                  font: `600 ${fontSize(writing, unit) * scale}px/${LINE_HEIGHT} ${FONT}`,
                  color: writing.color,
                  width: `${Math.max(4, ...writing.text.split("\n").map((l) => l.length)) + 2}ch`,
                }}
                onChange={(e) => setWriting({ ...writing, text: e.target.value })}
                onKeyDown={(e) => {
                  e.stopPropagation();
                  if (e.key === "Escape") setWriting(null);
                  else if (e.key === "Enter" && !e.shiftKey) commitText();
                  else return;
                  e.preventDefault();
                }}
              />
            )}
          </div>
        </div>
      </div>
      <footer>
        <button disabled={!loaded || finding || busy} onClick={() => void hidePrivate()} title="Finds e-mail addresses, phone numbers, card and bank numbers, passwords and keys, and blurs them">
          <Icon name="hide" size={16} />
          {finding ? "Looking…" : "Hide private info"}
        </button>
        <button aria-pressed={framing} className={framing ? "on" : undefined} disabled={!loaded} onClick={() => setFraming(!framing)} title="A background, rounded corners and a shadow, for sharing">
          <Icon name="sparkle" size={16} />
          Make it pretty
        </button>
        <span className="hint tip">{writing ? "Enter to finish, Shift Enter for a new line" : HINTS[tool]}</span>
        <span className="spacer" />
        <button className="quiet" title="Fit to window, or hold Ctrl and turn the wheel" onClick={() => (zoom === null ? zoomTo.current(actual) : setZoom(null))}>
          {Math.round(scale * devicePixelRatio * 100)}%
        </button>
        <span className="hint">
          {outer.w} × {outer.h}
        </span>
        <button onClick={askToLeave}>Cancel</button>
        <button disabled={!loaded || busy} title="Ctrl C" onClick={() => void finish("copy")}>
          <Icon name="copy" size={16} />
          Copy
        </button>
        <button className="primary" disabled={!loaded || busy} title="Enter" onClick={() => void finish("save")}>
          <Icon name="check" size={16} />
          {draft.fresh ? "Save" : "Save as copy"}
        </button>
      </footer>
      {asking && (
        <Leave fresh={draft.fresh} onStay={() => setAsking(false)} onKeep={() => void leave(true)} onDiscard={() => void leave(false)} />
      )}
    </div>
  );
}

const HINTS: Record<Tool, string> = {
  select: "Click something to move it, or drag its corners",
  arrow: "Drag towards what matters. Hold Shift for straight angles",
  line: "Drag to draw. Hold Shift for straight angles",
  box: "Drag around something. Hold Shift for a square",
  oval: "Drag around something. Hold Shift for a circle",
  pen: "Draw freely",
  marker: "Draw over text to highlight it",
  text: "Click where the text should go",
  step: "Click to place 1, 2, 3 and so on",
  blur: "Drag over what nobody should see. It cannot be undone once saved",
  crop: "Drag over the part to keep",
};

const NAMES: Record<PrivateSpot["kind"], string> = {
  email: "e-mail address",
  phone: "phone number",
  card: "card number",
  iban: "bank account number",
  ip: "network address",
  secret: "password or key",
};
const PLURALS: Record<string, string> = { "e-mail address": "e-mail addresses", "network address": "network addresses", "password or key": "passwords or keys" };

/** "2 e-mail addresses and 1 phone number" */
function listOf(spots: PrivateSpot[]): string {
  const counts = new Map<string, number>();
  for (const s of spots) counts.set(NAMES[s.kind], (counts.get(NAMES[s.kind]) ?? 0) + 1);
  const parts = [...counts].map(([name, n]) => `${n} ${t(n === 1 ? name : (PLURALS[name] ?? `${name}s`))}`);
  return parts.length > 1 ? `${parts.slice(0, -1).join(", ")}${t(" and ")}${parts.at(-1)}` : parts[0];
}

function FrameBar({ frame, onFrame }: { frame: Frame; onFrame: (f: Frame) => void }) {
  return (
    <div className="framebar" role="group" aria-label="Make it pretty">
      <span className="hint">Background</span>
      <div className="swatches" role="group" aria-label="Background">
        {BACKGROUNDS.map(([name, a, b]) => (
          <button
            key={name}
            title={name}
            aria-label={name}
            aria-pressed={frame.background === name}
            style={{ background: `linear-gradient(135deg, ${a()}, ${b()})` }}
            onClick={() => onFrame({ ...frame, background: name })}
          />
        ))}
      </div>
      <span className="divider" />
      <span className="hint">Space</span>
      <div className="segmented" role="group" aria-label="Space around">
        {["Small", "Medium", "Large"].map((name, i) => (
          <button key={name} aria-pressed={frame.space === i} onClick={() => onFrame({ ...frame, space: i })}>
            {name}
          </button>
        ))}
      </div>
      <span className="divider" />
      <label className="check">
        <input type="checkbox" checked={frame.round} onChange={(e) => onFrame({ ...frame, round: e.target.checked })} />
        <span>Round corners</span>
      </label>
      <label className="check">
        <input type="checkbox" checked={frame.shadow} onChange={(e) => onFrame({ ...frame, shadow: e.target.checked })} />
        <span>Shadow</span>
      </label>
    </div>
  );
}

const box = (r: Rect) => ({ x: r.x, y: r.y, width: Math.max(0, r.w), height: Math.max(0, r.h) });

/** First point at the top left, second at the bottom right. */
const upright = (s: Span): Span => {
  const a = areaOf(s);
  return { ...s, x1: a.x, y1: a.y, x2: a.x + a.w, y2: a.y + a.h };
};

function Selection({ shape, scale }: { shape: Shape; scale: number }) {
  const frame = useRef<SVGRectElement>(null);
  // Text and strokes are as large as they turn out, so ask the drawing itself.
  useLayoutEffect(() => {
    if (isSpan(shape) || !frame.current) return;
    const drawn = frame.current.ownerSVGElement?.querySelector<SVGGElement>(`g > g[data-id="${shape.id}"]`);
    if (!drawn) return;
    const b = drawn.getBBox();
    const pad = 6 / scale;
    for (const [name, value] of Object.entries({ x: b.x - pad, y: b.y - pad, width: b.width + 2 * pad, height: b.height + 2 * pad }))
      frame.current.setAttribute(name, String(value));
  });
  const line = { fill: "none", stroke: "#0a84ff", strokeWidth: 1.5 / scale, strokeDasharray: `${5 / scale}`, pointerEvents: "none" as const };
  if (!isSpan(shape)) return <rect ref={frame} {...line} />;
  const a = areaOf(shape);
  const corners: Point[] = isArea(shape)
    ? [[shape.x1, shape.y1], [shape.x2, shape.y1], [shape.x2, shape.y2], [shape.x1, shape.y2]]
    : [[shape.x1, shape.y1], [shape.x2, shape.y2]];
  return (
    <>
      {isArea(shape) && <rect {...box(a)} {...line} />}
      {corners.map(([x, y], i) => (
        <circle key={i} data-corner={i} className="corner" cx={x} cy={y} r={6 / scale} fill="#fff" stroke="#0a84ff" strokeWidth={2 / scale} />
      ))}
    </>
  );
}

function Leave({ fresh, onStay, onKeep, onDiscard }: { fresh: boolean; onStay: () => void; onKeep: () => void; onDiscard: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog
      ref={ref}
      onCancel={(e) => {
        e.preventDefault();
        onStay();
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      <form onSubmit={(e) => e.preventDefault()}>
        <h2>{fresh ? "This screenshot is not saved yet" : "Discard your drawing?"}</h2>
        <p>
          {fresh
            ? "You can save it the way it was captured, without drawings or blur."
            : "The screenshot in your library stays as it is."}
        </p>
        <footer>
          <button type="button" onClick={onStay}>
            Keep drawing
          </button>
          <button type="button" className="danger" onClick={onDiscard}>
            Discard
          </button>
          {fresh && (
            <button type="button" className="primary" autoFocus onClick={onKeep}>
              Save as captured
            </button>
          )}
        </footer>
      </form>
    </dialog>
  );
}
