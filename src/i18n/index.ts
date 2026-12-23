/**
 * The interface in another language. The words are written in English in the components; here they are
 * looked up in a translation (fr.json) when they appear on screen, so that components stay simple and
 * anything not translated yet still shows, in English. The Rust side reads the same file for what it
 * draws itself: the capture screen, the pin and the card, and its messages.
 *
 * Lookups: the exact text, then names of keys ("Shift" is "Maj"), then patterns for text with numbers
 * or names in it. In a pattern's result, $1 is the part as it was and {1} the part translated in turn.
 */
import fr from "./fr.json";

export type Language = "en" | "fr";

const STORED = "language";

/** The language this window shows, decided when it opens; changing it reloads the windows. */
export const language: Language = (() => {
  const stored = localStorage.getItem(STORED);
  if (stored === "en" || stored === "fr") return stored;
  return navigator.language.toLowerCase().startsWith("fr") ? "fr" : "en";
})();

/** For dates and numbers. */
export const locale = language === "fr" ? "fr-FR" : "en-US";

/** Remembers the language the engine decided on, and reloads if it is another one. */
export function followLanguage(decided: string | undefined) {
  if ((decided === "en" || decided === "fr") && decided !== language) {
    localStorage.setItem(STORED, decided);
    location.reload();
  } else if (decided === "en" || decided === "fr") {
    localStorage.setItem(STORED, decided);
  }
}

const words = new Map(Object.entries(fr.strings as Record<string, string>));
const keys = fr.keys as Record<string, string>;
const nouns = fr.nouns as unknown as Record<string, [string, string]>;
const patterns = (fr.patterns as [string, string][]).map(([from, to]) => [new RegExp(from), to] as const);
const KEY = /^(?:(?:Ctrl|Alt|Win|Tab|Home|End|PageUp|PageDown|Insert|F\d{1,2}|[A-Z0-9=+\-,.]|Print Screen|[A-Za-z]+)(?:\s|\+|$))+$/;

/** The French for `text`, or null if there is none. */
export function translate(text: string, depth = 0): string | null {
  const exact = words.get(text);
  if (exact !== undefined) return exact;
  if (KEY.test(text)) {
    const replaced = text.replace("Print Screen", "PrintScreen");
    const tokens = replaced.split(/(\s|\+)/);
    if (tokens.some((t) => t in keys) && tokens.every((t) => t in keys || /^(\s|\+|Ctrl|Alt|Win|Tab|F\d{1,2}|.)$/.test(t))) {
      return tokens.map((t) => keys[t] ?? t).join("");
    }
  }
  if (depth > 2) return null;
  for (const [from, to] of patterns) {
    const m = from.exec(text);
    if (!m) continue;
    return to
      .replace(/\{(\d)\}/g, (_, i: string) => translate(m[+i] ?? "", depth + 1) ?? m[+i] ?? "")
      .replace(/\$(\d)/g, (_, i: string) => m[+i] ?? "");
  }
  return null;
}

/** For text that does not go through the page, such as the titles of Windows dialogs. */
export const t = (text: string): string => (language === "fr" ? (translate(text) ?? text) : text);

/** "1 screenshot", "3 screenshots": in French "1 capture", "3 captures". */
export function nounFor(n: number, one: string, many: string): string {
  if (language !== "fr") return n === 1 ? one : many;
  const fr = nouns[one];
  return fr ? fr[n === 1 || n === 0 ? 0 : 1] : n === 1 ? one : many;
}

// ---------------------------------------------------------------- the page

/** Your own words: names of files, collections and tags, text read from pictures. */
const LEAVE = '[translate="no"], .name, .snippet, .path, .selectable, textarea, input, script, style, code, pre';
const ATTRIBUTES = ["title", "aria-label", "placeholder"];

/** What we wrote last, so that our own change is not translated again. */
const written = new WeakMap<Node, string>();
const writtenAttributes = new WeakMap<Element, Map<string, string>>();

function translateText(node: Text) {
  const value = node.nodeValue;
  if (!value || written.get(node) === value) return;
  const trimmed = value.trim();
  if (!/[A-Za-z]/.test(trimmed) || node.parentElement?.closest(LEAVE)) return;
  const french = translate(trimmed);
  if (french === null) return;
  const out = value.replace(trimmed, french);
  written.set(node, out);
  node.nodeValue = out;
}

function translateAttribute(element: Element, name: string) {
  const value = element.getAttribute(name);
  const mine = writtenAttributes.get(element);
  if (!value || mine?.get(name) === value || element.closest('[translate="no"]')) return;
  const french = translate(value.trim());
  if (french === null) return;
  if (mine) mine.set(name, french);
  else writtenAttributes.set(element, new Map([[name, french]]));
  element.setAttribute(name, french);
}

function translateTree(root: Node) {
  if (root.nodeType === Node.TEXT_NODE) return translateText(root as Text);
  if (!(root instanceof Element)) return;
  for (const name of ATTRIBUTES) if (root.hasAttribute(name)) translateAttribute(root, name);
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (n.nodeType === Node.TEXT_NODE) translateText(n as Text);
    else for (const name of ATTRIBUTES) if ((n as Element).hasAttribute(name)) translateAttribute(n as Element, name);
  }
}

/** Translates the page as it is drawn, for as long as the window is open. */
export function translatePage() {
  if (language === "en") return;
  document.documentElement.lang = "fr";
  translateTree(document.body);
  new MutationObserver((changes) => {
    for (const c of changes) {
      if (c.type === "characterData") translateText(c.target as Text);
      else if (c.type === "attributes") translateAttribute(c.target as Element, c.attributeName!);
      else c.addedNodes.forEach(translateTree);
    }
  }).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ATTRIBUTES });
}
