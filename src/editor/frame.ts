/** "Make it pretty": a background, space, rounded corners and a shadow around a picture, for sharing. */

export interface Frame {
  /** One of the names in BACKGROUNDS. */
  background: string;
  /** 0, 1 or 2: small, medium or large. */
  space: number;
  round: boolean;
  shadow: boolean;
}

/** What a frame comes to for a picture of a certain size, in its pixels. */
export interface Backdrop {
  pad: number;
  radius: number;
  colors: [string, string];
}

const fixed = (color: string) => () => color;
const accent = () => getComputedStyle(document.documentElement).getPropertyValue("--accent").trim() || "#7c8cff";

/** Name, first and second color of the gradient. Colors are read when used: the accent may change. */
export const BACKGROUNDS: [string, () => string, () => string][] = [
  ["Your color", accent, () => darker(accent(), 0.55)],
  ["Ocean", fixed("#2193b0"), fixed("#6dd5ed")],
  ["Sunset", fixed("#ff7e5f"), fixed("#feb47b")],
  ["Grape", fixed("#8e2de2"), fixed("#4a00e0")],
  ["Mint", fixed("#43e97b"), fixed("#38f9d7")],
  ["Peach", fixed("#ffecd2"), fixed("#fcb69f")],
  ["Night", fixed("#232526"), fixed("#414345")],
  ["White", fixed("#ffffff"), fixed("#e9ecf2")],
];

const DEFAULT: Frame = { background: "Ocean", space: 1, round: true, shadow: true };

export function rememberedFrame(): Frame {
  try {
    const saved = { ...DEFAULT, ...JSON.parse(localStorage.editorFrame ?? "{}") } as Frame;
    return BACKGROUNDS.some((b) => b[0] === saved.background) ? saved : DEFAULT;
  } catch {
    return DEFAULT;
  }
}

/** Space grows with the picture, from its shorter side, so that long pages get no huge borders. */
export function frameOf(f: Frame, area: { w: number; h: number }): Backdrop {
  const short = Math.min(area.w, area.h);
  const pad = Math.max(16, Math.round(short * ([0.06, 0.1, 0.16][f.space] ?? 0.1)));
  const radius = f.round ? Math.round(Math.min(40, Math.max(6, short * 0.02))) : 0;
  const background = BACKGROUNDS.find((b) => b[0] === f.background) ?? BACKGROUNDS[1];
  return { pad, radius, colors: [background[1](), background[2]()] };
}

/** The picture on its background, as the editor shows it. */
export function framed(picture: ImageData, f: Frame, b: Backdrop): ImageData {
  const [w, h] = [picture.width, picture.height];
  const canvas = document.createElement("canvas");
  canvas.width = w + 2 * b.pad;
  canvas.height = h + 2 * b.pad;
  const c = canvas.getContext("2d", { willReadFrequently: true })!;
  const gradient = c.createLinearGradient(0, 0, canvas.width, canvas.height);
  gradient.addColorStop(0, b.colors[0]);
  gradient.addColorStop(1, b.colors[1]);
  c.fillStyle = gradient;
  c.fillRect(0, 0, canvas.width, canvas.height);
  const shape = () => {
    c.beginPath();
    c.roundRect(b.pad, b.pad, w, h, b.radius);
  };
  if (f.shadow) {
    c.save();
    c.shadowColor = "rgba(0, 0, 0, 0.35)";
    c.shadowBlur = b.pad * 0.45;
    c.shadowOffsetY = b.pad * 0.12;
    c.fillStyle = "#000";
    shape();
    c.fill();
    c.restore();
  }
  const layer = document.createElement("canvas");
  layer.width = w;
  layer.height = h;
  layer.getContext("2d")!.putImageData(picture, 0, 0);
  c.save();
  shape();
  c.clip();
  c.drawImage(layer, b.pad, b.pad);
  c.restore();
  return c.getImageData(0, 0, canvas.width, canvas.height);
}

function darker(hex: string, by: number): string {
  if (!/^#[0-9a-f]{6}$/i.test(hex)) return hex;
  const part = (i: number) => Math.round(parseInt(hex.slice(i, i + 2), 16) * by);
  return `#${[1, 3, 5].map((i) => part(i).toString(16).padStart(2, "0")).join("")}`;
}
