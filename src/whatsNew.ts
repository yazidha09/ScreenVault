/**
 * What is new, read from the notes of a release (see scripts/release.mjs). The notes are plain text from the
 * internet: they are only ever shown as text. A release may carry the changes of several versions, each under
 * a line "Version 1.2.3", so that someone who skipped one still learns what it brought.
 */

export interface Change {
  /** The few words before a colon, shown in bold: "PDF" in "PDF: select screenshots and…". */
  title: string | null;
  text: string;
  point: boolean;
}
export interface Section {
  version: string;
  changes: Change[];
}

const HEADING = /^Version (\d+(?:\.\d+)*)$/;
const POINT = /^[-*•]\s+/;

/** True when version `a` comes after `b`. */
export function isNewer(a: string, b: string): boolean {
  const x = a.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const y = b.split(".").map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d > 0;
  }
  return false;
}

function titled(text: string, point: boolean): Change {
  const m = /^([^:.]{2,40}):\s+(.+)$/s.exec(text);
  if (m && m[1].trim().split(/\s+/).length <= 6) return { title: m[1].trim(), text: m[2].charAt(0).toUpperCase() + m[2].slice(1), point };
  return { title: null, text, point };
}

/**
 * The changes of each version after `current` up to `newest`, newest first. Notes without headings belong to
 * `newest`.
 */
export function sections(notes: string, newest: string, current: string): Section[] {
  const all: Section[] = [];
  let section: Section | null = null;
  /** The change a line that goes on belongs to. */
  let open: { text: string; point: boolean } | null = null;
  const lines: { text: string; point: boolean }[][] = [];
  for (const raw of notes.replace(/\r\n?/g, "\n").split("\n")) {
    const line = raw.trim();
    const heading = HEADING.exec(line);
    if (heading) {
      section = { version: heading[1], changes: [] };
      all.push(section);
      lines.push([]);
      open = null;
      continue;
    }
    if (!line) {
      open = null;
      continue;
    }
    if (!section) {
      section = { version: newest, changes: [] };
      all.push(section);
      lines.push([]);
    }
    const point = POINT.exec(line);
    if (point) {
      open = { text: line.slice(point[0].length), point: true };
      lines[lines.length - 1].push(open);
    } else if (open) {
      open.text += ` ${line}`;
    } else {
      open = { text: line, point: false };
      lines[lines.length - 1].push(open);
    }
  }
  all.forEach((s, i) => (s.changes = lines[i].map((l) => titled(l.text, l.point))));
  const filled = all.filter((s) => s.changes.length);
  const wanted = filled.filter((s) => isNewer(s.version, current) && !isNewer(s.version, newest));
  return wanted.length ? wanted : filled.slice(0, 1);
}
