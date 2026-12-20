/** What can be drawn on a picture. Everything is in pixels of the picture. */

export type Tool =
  | "select" | "arrow" | "line" | "box" | "oval" | "pen" | "marker" | "text" | "step" | "blur" | "crop";

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Base {
  id: number;
  color: string;
  /** 0 small, 1 medium, 2 large. */
  size: number;
}
/** Drawn between two points. */
export interface Span extends Base {
  kind: "arrow" | "line" | "box" | "oval" | "blur";
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  fill?: boolean;
}
export interface Stroke extends Base {
  kind: "pen" | "marker";
  points: [number, number][];
}
export interface Label extends Base {
  kind: "text" | "step";
  x: number;
  y: number;
  text: string;
}
export type Shape = Span | Stroke | Label;

export const isSpan = (s: Shape): s is Span => "x1" in s;
export const isArea = (s: Shape) => s.kind === "box" || s.kind === "oval" || s.kind === "blur";

const WIDTHS = [3, 5, 9];
const FONTS = [18, 26, 42];
export const strokeWidth = (s: Base, unit: number) => WIDTHS[s.size] * unit;
export const fontSize = (s: Base, unit: number) => FONTS[s.size] * unit;
export const LINE_HEIGHT = 1.25;
export const FONT = '"Segoe UI", system-ui, sans-serif';

export const between = (a: [number, number], b: [number, number]): Rect => ({
  x: Math.min(a[0], b[0]),
  y: Math.min(a[1], b[1]),
  w: Math.abs(a[0] - b[0]),
  h: Math.abs(a[1] - b[1]),
});
export const areaOf = (s: Span) => between([s.x1, s.y1], [s.x2, s.y2]);

export function moved(s: Shape, dx: number, dy: number): Shape {
  if (isSpan(s)) return { ...s, x1: s.x1 + dx, y1: s.y1 + dy, x2: s.x2 + dx, y2: s.y2 + dy };
  if ("points" in s) return { ...s, points: s.points.map(([x, y]) => [x + dx, y + dy]) };
  return { ...s, x: s.x + dx, y: s.y + dy };
}

/** Too small to have been meant: a click without dragging. */
export function isSpeck(s: Shape, unit: number): boolean {
  if (isSpan(s)) return Math.hypot(s.x2 - s.x1, s.y2 - s.y1) < 5 * unit;
  if ("points" in s) return s.points.length < 2;
  return !s.text.trim();
}

/** Black or white, whichever stands out from a colour. */
export function contrast(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return r * 0.3 + g * 0.59 + b * 0.11 > 150 ? "#101114" : "#ffffff";
}

// ---------------------------------------------------------------- blur

const blurs = new Map<string, HTMLCanvasElement>();

/** Forgets the blurs of an earlier picture. */
export const clearBlurs = () => blurs.clear();

/**
 * What is left of a blurred area: a few averaged cells, each a little off. Nothing else of the area
 * is kept or saved, so what it showed cannot be brought back.
 */
export function blurred(picture: HTMLImageElement, s: Span, unit: number): HTMLCanvasElement | null {
  const a = areaOf(s);
  const x = Math.max(0, Math.floor(a.x));
  const y = Math.max(0, Math.floor(a.y));
  const w = Math.min(picture.naturalWidth, Math.ceil(a.x + a.w)) - x;
  const h = Math.min(picture.naturalHeight, Math.ceil(a.y + a.h)) - y;
  if (w < 1 || h < 1) return null;
  const key = [x, y, w, h, s.size].join();
  const known = blurs.get(key);
  if (known) return known;
  const cell = Math.min(40 * unit, Math.max(14 * unit, Math.min(w, h) / 3)) * [0.8, 1, 1.7][s.size];
  const cells = document.createElement("canvas");
  cells.width = Math.max(1, Math.round(w / cell));
  cells.height = Math.max(1, Math.round(h / cell));
  // Averages every pixel of a cell. Scaling down in one step would only look at some of them.
  const full = document.createElement("canvas");
  full.width = w;
  full.height = h;
  const source = full.getContext("2d", { willReadFrequently: true })!;
  source.drawImage(picture, x, y, w, h, 0, 0, w, h);
  const pixels = source.getImageData(0, 0, w, h).data;
  const sums = new Float64Array(cells.width * cells.height * 4);
  for (let py = 0; py < h; py++) {
    const row = Math.floor((py * cells.height) / h) * cells.width;
    for (let px = 0; px < w; px++) {
      const to = (row + Math.floor((px * cells.width) / w)) * 4;
      const from = (py * w + px) * 4;
      sums[to] += pixels[from];
      sums[to + 1] += pixels[from + 1];
      sums[to + 2] += pixels[from + 2];
      sums[to + 3]++;
    }
  }
  const target = cells.getContext("2d")!;
  const out = target.createImageData(cells.width, cells.height);
  for (let i = 0; i < sums.length; i += 4) {
    const off = (Math.random() - 0.5) * 22;
    for (let c = 0; c < 3; c++) out.data[i + c] = sums[i + c] / sums[i + 3] + off;
    out.data[i + 3] = 255;
  }
  target.putImageData(out, 0, 0);
  if (blurs.size > 300) blurs.clear();
  blurs.set(key, cells);
  return cells;
}

// ---------------------------------------------------------------- drawing

function arrowPath(s: Span, unit: number): string {
  const width = strokeWidth(s, unit);
  const length = Math.hypot(s.x2 - s.x1, s.y2 - s.y1) || 1;
  const [ux, uy] = [(s.x2 - s.x1) / length, (s.y2 - s.y1) / length];
  const head = Math.min(width * 4.2, length * 0.7);
  const half = head * 0.48;
  const at = (along: number, across: number) => `${s.x1 + ux * along - uy * across} ${s.y1 + uy * along + ux * across}`;
  const neck = length - head * 0.88;
  return [
    `M${at(0, width * 0.3)}`,
    `L${at(neck, width * 0.5)}`,
    `L${at(length - head, half)}`,
    `L${at(length, 0)}`,
    `L${at(length - head, -half)}`,
    `L${at(neck, -width * 0.5)}`,
    `L${at(0, -width * 0.3)}`,
    "Z",
  ].join(" ");
}

/** A smooth line through the points. */
function strokePath(points: [number, number][]): string {
  let d = `M${points[0].join(" ")}`;
  for (let i = 1; i < points.length - 1; i++) {
    const [x, y] = points[i];
    d += ` Q${x} ${y} ${(x + points[i + 1][0]) / 2} ${(y + points[i + 1][1]) / 2}`;
  }
  return `${d} L${points.at(-1)!.join(" ")}`;
}

/** One shape. Blurs are not drawn here: they belong to the picture below the drawings. */
export function Drawn({ shape: s, unit }: { shape: Shape; unit: number }) {
  const width = strokeWidth(s, unit);
  if (isSpan(s)) {
    const a = areaOf(s);
    const look = {
      fill: s.fill ? s.color : "none",
      stroke: s.color,
      strokeWidth: width,
      strokeLinejoin: "round" as const,
    };
    if (s.kind === "arrow") return <path d={arrowPath(s, unit)} fill={s.color} stroke={s.color} strokeWidth={unit} strokeLinejoin="round" />;
    if (s.kind === "line")
      return <line x1={s.x1} y1={s.y1} x2={s.x2} y2={s.y2} stroke={s.color} strokeWidth={width} strokeLinecap="round" />;
    if (s.kind === "box") return <rect x={a.x} y={a.y} width={a.w} height={a.h} rx={s.fill ? 0 : 2 * unit} {...look} />;
    if (s.kind === "oval")
      return <ellipse cx={a.x + a.w / 2} cy={a.y + a.h / 2} rx={a.w / 2} ry={a.h / 2} {...look} />;
    return null;
  }
  if ("points" in s)
    return (
      <path
        d={strokePath(s.points)}
        fill="none"
        stroke={s.color}
        strokeWidth={s.kind === "marker" ? width * 4 : width}
        strokeLinecap="round"
        strokeLinejoin="round"
        opacity={s.kind === "marker" ? 0.4 : undefined}
      />
    );
  const font = fontSize(s, unit);
  if (s.kind === "step") {
    const r = font * 0.85;
    return (
      <>
        <circle cx={s.x} cy={s.y} r={r} fill={s.color} stroke={contrast(s.color)} strokeWidth={font * 0.07} />
        <text
          x={s.x}
          y={s.y + font * 0.36}
          textAnchor="middle"
          fontFamily={FONT}
          fontWeight={700}
          fontSize={s.text.length > 2 ? font * 0.75 : font}
          fill={contrast(s.color)}
        >
          {s.text}
        </text>
      </>
    );
  }
  return (
    <text
      fontFamily={FONT}
      fontWeight={600}
      fontSize={font}
      fill={s.color}
      stroke={contrast(s.color)}
      strokeWidth={font * 0.14}
      strokeLinejoin="round"
      paintOrder="stroke"
      xmlSpace="preserve"
    >
      {s.text.split("\n").map((line, i) => (
        <tspan key={i} x={s.x} y={s.y + font * (1 + i * LINE_HEIGHT)}>
          {line || " "}
        </tspan>
      ))}
    </text>
  );
}

/** Puts the picture, its blurs and the drawings together. `drawings` is the SVG group showing them. */
export async function flatten(
  picture: HTMLImageElement,
  shapes: Shape[],
  drawings: SVGGElement,
  area: Rect,
  unit: number,
): Promise<ImageData> {
  const canvas = document.createElement("canvas");
  canvas.width = area.w;
  canvas.height = area.h;
  const c = canvas.getContext("2d", { willReadFrequently: true })!;
  c.translate(-area.x, -area.y);
  c.drawImage(picture, 0, 0);
  for (const s of shapes) {
    if (s.kind !== "blur") continue;
    const cells = blurred(picture, s as Span, unit);
    const a = areaOf(s as Span);
    if (cells) c.drawImage(cells, a.x, a.y, a.w, a.h);
  }
  if (shapes.some((s) => s.kind !== "blur")) {
    const view = `viewBox="${area.x} ${area.y} ${area.w} ${area.h}" width="${area.w}" height="${area.h}"`;
    const inner = new XMLSerializer().serializeToString(drawings);
    const url = URL.createObjectURL(
      new Blob([`<svg xmlns="http://www.w3.org/2000/svg" ${view}>${inner}</svg>`], { type: "image/svg+xml" }),
    );
    try {
      const layer = new Image();
      layer.src = url;
      await layer.decode();
      c.drawImage(layer, area.x, area.y);
    } finally {
      URL.revokeObjectURL(url);
    }
  }
  return c.getImageData(0, 0, area.w, area.h);
}
