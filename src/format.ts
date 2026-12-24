import { locale, nounFor } from "./i18n";

const DAY = 86_400_000;

export function bytes(n: number): string {
  // French writes octets: Ko, Mo, Go.
  const french = locale === "fr-FR";
  if (n < 1000) return `${n} ${french ? "o" : "B"}`;
  const units = french ? ["Ko", "Mo", "Go", "To"] : ["KB", "MB", "GB", "TB"];
  let i = -1;
  do {
    n /= 1000;
    i++;
  } while (n >= 999.5 && i < units.length - 1);
  return `${n < 10 ? n.toFixed(1) : Math.round(n)} ${units[i]}`;
}

export function clock(ms: number): string {
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export const number = (n: number) => n.toLocaleString(locale);
export const plural = (n: number, one: string, many = `${one}s`) => `${number(n)} ${nounFor(n, one, many)}`;

const time = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" });
const short = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });
const shortYear = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short", year: "numeric" });
const full = new Intl.DateTimeFormat(locale, { dateStyle: "long", timeStyle: "short" });
const monthName = new Intl.DateTimeFormat(locale, { month: "long", year: "numeric" });
const monthOnly = new Intl.DateTimeFormat(locale, { month: "long" });

export const longDate = (ms: number) => full.format(ms);
const weekday = new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "short" });

/** How dates written in a search are named on their chip: "March 2026", "Monday, Dec 21". */
export const DATE_NAMES = { month: (year: number, m: number) => month(year, m), day: (ms: number) => weekday.format(ms) };

/** The later of two starts and the earlier of two ends, either of which may be missing. */
export const later = (a: number | null, b: number | null | undefined) => (a === null ? (b ?? null) : b == null ? a : Math.max(a, b));
export const earlier = (a: number | null, b: number | null | undefined) => (a === null ? (b ?? null) : b == null ? a : Math.min(a, b));
export const month = (year: number, m: number) => monthName.format(new Date(year, m - 1, 1));
export const monthOfYear = (m: number) => monthOnly.format(new Date(2000, m - 1, 1));

export function startOfDay(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

/** Local midnight `n` days before the given one (safe across clock changes). */
export function daysBefore(midnight: number, n: number): number {
  return startOfDay(midnight - n * DAY + DAY / 2);
}

export function briefDate(ms: number): string {
  const today = startOfDay(Date.now());
  if (ms >= today) return time.format(ms);
  return new Date(ms).getFullYear() === new Date().getFullYear()
    ? `${short.format(ms)}, ${time.format(ms)}`
    : shortYear.format(ms);
}

/** Returns a function naming the timeline section a date belongs to. */
export function timelineSections(now = Date.now()): (ms: number) => string {
  const today = startOfDay(now);
  const tomorrow = daysBefore(today, -1);
  const yesterday = daysBefore(today, 1);
  const d = new Date(now);
  const week = daysBefore(today, (d.getDay() + 6) % 7); // weeks start on Monday
  const thisMonth = new Date(d.getFullYear(), d.getMonth(), 1).getTime();
  return (ms) => {
    if (ms >= tomorrow) return "Upcoming"; // a camera or file with a wrong clock
    if (ms >= today) return "Today";
    if (ms >= yesterday) return "Yesterday";
    if (ms >= week) return "This week";
    if (ms >= thisMonth) return "This month";
    return monthName.format(ms);
  };
}
