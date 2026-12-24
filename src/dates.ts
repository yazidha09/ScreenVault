/**
 * Dates written in a search, in English or French: "yesterday", "last week", "march", "hier", "le mois
 * dernier", "il y a 3 jours". The first one found becomes a date filter and is taken out of the words
 * searched for. Words in quotes are left alone, so "paid today" in quotes still finds those words.
 */

const DAY = 86_400_000;

export interface Dated {
  /** What is left to search for. */
  text: string;
  from: number;
  /** Exclusive; null for "until now". */
  to: number | null;
  /** In English: the page translates it, like every label. Months and days come from `name`. */
  label: string;
}

/** How months and days are named in the interface. */
export interface Names {
  month: (year: number, month: number) => string;
  day: (ms: number) => string;
}

const startOfDay = (ms: number) => {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
};
/** Local midnight `n` days after `midnight`, safe across clock changes. */
const addDays = (midnight: number, n: number) => startOfDay(midnight + n * DAY + DAY / 2);
const monthStart = (year: number, month: number) => new Date(year, month, 1).getTime();

const MONTHS = [
  ["january", "janvier"],
  ["february", "fevrier"],
  ["march", "mars"],
  ["april", "avril"],
  ["may", "mai"],
  ["june", "juin"],
  ["july", "juillet"],
  ["august", "aout"],
  ["september", "septembre"],
  ["october", "octobre"],
  ["november", "novembre"],
  ["december", "decembre"],
];
const WEEKDAYS = [
  ["sunday", "dimanche"],
  ["monday", "lundi"],
  ["tuesday", "mardi"],
  ["wednesday", "mercredi"],
  ["thursday", "jeudi"],
  ["friday", "vendredi"],
  ["saturday", "samedi"],
];

/** Lowercase, without accents, one character for one, so that positions still match the original. */
function plain(text: string): string {
  return [...text]
    .map((c) => {
      const lower = c.toLowerCase();
      if (lower.length !== 1) return c;
      if (lower === "’") return "'";
      return lower.normalize("NFD")[0];
    })
    .join("");
}

const words = (list: string[][]) => list.flat().join("|");
/** Short names, with a day number only: "dec 15", "15 déc". */
const SHORT = ["jan", "feb|fev|fevr", "mar", "apr|avr", "", "jun", "jul|juil", "aug", "sep|sept", "oct", "nov", "dec"];
const MONTH_WORD = `(${words(MONTHS)}|${SHORT.filter(Boolean).join("|")})\\.?`;
const monthOf = (word: string) => {
  const w = word.replace(".", "");
  const full = MONTHS.findIndex((names) => names.includes(w));
  return full >= 0 ? full : SHORT.findIndex((s) => s.split("|").includes(w));
};

/** One day of a month; without a year, the latest one that is not ahead. */
function oneDay(day: number, month: number, year: string | undefined, today: number, names: Names) {
  if (month < 0 || day < 1 || day > 31) return null;
  const now = new Date(today);
  let y = year ? Number(year) : now.getFullYear();
  if (!year && new Date(y, month, day).getTime() > today) y -= 1;
  const from = new Date(y, month, day).getTime();
  if (new Date(from).getDate() !== day) return null; // the 31st of a month that has 30 days
  return { from, to: addDays(from, 1), label: names.day(from) };
}

type Rule = [RegExp, (m: RegExpExecArray, today: number, names: Names) => { from: number; to: number | null; label: string } | null];

const RULES: Rule[] = [
  [/(?:day before yesterday|avant[- ]hier)/, (_, today) => ({ from: addDays(today, -2), to: addDays(today, -1), label: "Day before yesterday" })],
  [/(?:today|aujourd'? ?hui)/, (_, today) => ({ from: today, to: addDays(today, 1), label: "Today" })],
  [/(?:yesterday|hier)/, (_, today) => ({ from: addDays(today, -1), to: today, label: "Yesterday" })],
  [/(?:last week|(?:la )?semaine derniere)/, (_, today) => {
    const week = addDays(today, -((new Date(today).getDay() + 6) % 7));
    return { from: addDays(week, -7), to: week, label: "Last week" };
  }],
  [/(?:this week|cette semaine)/, (_, today) => ({ from: addDays(today, -((new Date(today).getDay() + 6) % 7)), to: null, label: "This week" })],
  [/(?:last month|(?:le )?mois dernier)/, (_, today) => {
    const d = new Date(today);
    return { from: monthStart(d.getFullYear(), d.getMonth() - 1), to: monthStart(d.getFullYear(), d.getMonth()), label: "Last month" };
  }],
  [/(?:this month|ce mois[- ]ci|ce mois)/, (_, today) => {
    const d = new Date(today);
    return { from: monthStart(d.getFullYear(), d.getMonth()), to: null, label: "This month" };
  }],
  [/(?:last year|(?:l'? ?)?annee derniere)/, (_, today) => {
    const y = new Date(today).getFullYear();
    return { from: monthStart(y - 1, 0), to: monthStart(y, 0), label: "Last year" };
  }],
  [/(?:this year|cette annee)/, (_, today) => ({ from: monthStart(new Date(today).getFullYear(), 0), to: null, label: "This year" })],
  [/(?:(?:the )?(?:last|past) (\d{1,3}) days|(?:les )?(\d{1,3}) derniers jours)/, (m, today) => {
    const n = Number(m[1] ?? m[2]);
    return n > 0 ? { from: addDays(today, -(n - 1)), to: null, label: `Last ${n} days` } : null;
  }],
  [/(?:(\d{1,3}) days? ago|il y a (\d{1,3}) jours?)/, (m, today, names) => {
    const from = addDays(today, -Number(m[1] ?? m[2]));
    return { from, to: addDays(from, 1), label: names.day(from) };
  }],
  // "december 15", "dec 15th, 2025"
  [new RegExp(`${MONTH_WORD} (\\d{1,2})(?:st|nd|rd|th)?(?:,? (\\d{4}))?`), (m, today, names) => oneDay(Number(m[2]), monthOf(m[1]), m[3], today, names)],
  // "15 décembre", "le 1er mars 2025", "15th of december"
  [new RegExp(`(?:le )?(\\d{1,2})(?:st|nd|rd|th|er)? (?:of )?${MONTH_WORD}(?: (\\d{4}))?`), (m, today, names) => oneDay(Number(m[1]), monthOf(m[2]), m[3], today, names)],
  // "may" is also a common English word: only as a month with a year, or after "in".
  [new RegExp(`(?:(in|en) )?(${words(MONTHS)})(?: (\\d{4}))?`), (m, today, names) => {
    if (m[2] === "may" && !m[1] && !m[3]) return null;
    const month = MONTHS.findIndex((names) => names.includes(m[2]));
    const now = new Date(today);
    const year = m[3] ? Number(m[3]) : month <= now.getMonth() ? now.getFullYear() : now.getFullYear() - 1;
    return { from: monthStart(year, month), to: monthStart(year, month + 1), label: names.month(year, month + 1) };
  }],
  [new RegExp(`(?:(?:on|le) )?(${words(WEEKDAYS)})(?: (dernier|last))?`), (m, today, names) => {
    const day = WEEKDAYS.findIndex((names) => names.includes(m[1]));
    let back = (new Date(today).getDay() - day + 7) % 7;
    if (m[2] && back === 0) back = 7;
    const from = addDays(today, -back);
    return { from, to: addDays(from, 1), label: names.day(from) };
  }],
  [/(?:in|en) (\d{4})/, (m) => {
    const y = Number(m[1]);
    return y > 1990 && y < 2200 ? { from: monthStart(y, 0), to: monthStart(y + 1, 0), label: String(y) } : null;
  }],
];

/** The first date written in `text`, if any. */
export function datesIn(text: string, names: Names, now = Date.now()): Dated | null {
  const flat = plain(text);
  // Positions inside quotes are not looked at.
  const quoted = [...flat.matchAll(/"[^"]*"?/g)].map((m) => [m.index, m.index + m[0].length]);
  const today = startOfDay(now);
  for (const [rule, make] of RULES) {
    const pattern = new RegExp(`(?<![\\p{L}\\d])(?:(since|depuis|from|du) )?${rule.source}(?![\\p{L}\\d])`, "gu");
    for (const m of flat.matchAll(pattern)) {
      if (quoted.some(([a, b]) => m.index >= a && m.index < b)) continue;
      const inner = new RegExp(rule.source).exec(m[0].slice(m[1] ? m[1].length + 1 : 0)) as RegExpExecArray;
      const found = inner && make(inner, today, names);
      if (!found) continue;
      const since = !!m[1] && m[1] !== "from" && m[1] !== "du";
      const rest = (text.slice(0, m.index) + " " + text.slice(m.index + m[0].length)).replace(/\s+/g, " ").trim();
      return {
        text: rest,
        from: found.from,
        to: since ? null : found.to,
        label: since ? `Since ${found.label.toLowerCase()}` : found.label,
      };
    }
  }
  return null;
}
