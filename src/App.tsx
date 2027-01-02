import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { datesIn } from "./dates";
import { t } from "./i18n";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type ActionId, ACTIONS, actionFor, comboOf, keysFor } from "./actions";
import {
  api,
  EVERYTHING,
  type ImportSummary,
  type Item,
  isPdf,
  isVideo,
  type LabelKind,
  type Labels,
  type Progress,
  type Query,
  type SavedSearch,
  type Sort,
} from "./api";
import { Duplicates } from "./components/Duplicates";
import { Cleanup } from "./components/Cleanup";
import { Trim } from "./components/Trim";
import { PhoneDialog } from "./components/PhoneDialog";
import { Vault } from "./components/Vault";
import { Popover } from "./components/Popover";
import { Empty, NoMatches } from "./components/Empty";
import { Gallery } from "./components/Gallery";
import { Icon, type IconName } from "./components/Icon";
import { type Command, Palette, ShortcutHelp } from "./components/Palette";
import { PdfDialog } from "./components/PdfDialog";
import { copySmaller, Lightbox, pinItem, Preview } from "./components/Preview";
import { reportJob, Settings, SIZES, type Tab, THEMES, withTheme } from "./components/Settings";
import { createLabel, Sidebar, type View } from "./components/Sidebar";
import { Thanks } from "./components/Thanks";
import { Update } from "./components/Update";
import { type Filters, NO_FILTERS, pickAndImport, Toolbar, upToDate } from "./components/Toolbar";
import { Tour } from "./components/Tour";
import { DATE_NAMES, daysBefore, earlier, later, number, plural, startOfDay } from "./format";
import { ask, attempt, toast } from "./overlays";
import { useGallery } from "./useGallery";
import { cachedSettings, useSettings } from "./useSettings";

const DEBOUNCE = 110;
const RECENT_DAYS = 7;
const TITLES = {
  all: "All screenshots",
  recent: "Recently added",
  favorites: "Favorites",
  duplicates: "Duplicates",
  cleanup: "Clean up",
  vault: "Vault",
  settings: "Settings",
};

/** What a saved search remembers besides its collection or tag. */
interface SavedQuery {
  text: string;
  sort: Sort;
  filters: Filters;
  page: "all" | "recent" | "favorites";
}

const ACTION_ICONS: Partial<Record<ActionId, IconName>> = {
  search: "search",
  quickFind: "search",
  help: "keyboard",
  settings: "gear",
  capture: "camera",
  captureText: "text",
  captureEdit: "edit",
  captureScroll: "scroll",
  captureScreen: "image",
  recordVideo: "video",
  recordGif: "image",
  draw: "edit",
  importFiles: "import",
  importFolder: "import",
  fromPhone: "phone",
  paste: "image",
  goAll: "grid",
  goRecent: "clock",
  goFavorites: "star",
  goDuplicates: "layers",
  goCleanup: "broom",
  goVault: "lock",
  captureTable: "table",
  copyTable: "table",
  toVault: "lock",
  trim: "scissors",
  favorite: "star",
  copyImage: "copy",
  copyText: "text",
  copySmaller: "shrink",
  pinItem: "pin",
  openFile: "open",
  reveal: "folder",
  rename: "edit",
  delete: "trash",
  saveSearch: "bookmark",
  theme: "palette",
};

const canTrim = (i: Item) => i.fileFormat === "mp4" || i.fileFormat === "gif";

/** Whether an action succeeded; failures have been shown to the user. */
const succeeds = async (action: Promise<unknown>) => (await attempt(action.then(() => true))) === true;

export function App() {
  const hook = useSettings();
  const s = hook.view?.settings;
  const { save, adjust } = hook;
  const keys = s?.shortcuts ?? {};
  const [view, setView] = useState<View>(() => ({ page: cachedSettings().startPage ?? "all" }));
  const [savedId, setSavedId] = useState<number | null>(null);
  const [tab, setTab] = useState<Tab>("general");
  const [text, setText] = useState("");
  const [searched, setSearched] = useState("");
  /** The user asked for a date word in the search to be searched as a word. */
  const [literal, setLiteral] = useState(false);
  useEffect(() => setLiteral(false), [searched]);
  const dated = useMemo(() => (literal ? null : datesIn(searched, DATE_NAMES)), [searched, literal]);
  const words = dated ? dated.text : searched;
  const [browseSort, setBrowseSort] = useState<Sort>("newest");
  const [searchSort, setSearchSort] = useState<Sort>("relevance");
  const [filters, setFilters] = useState<Filters>(NO_FILTERS);
  const [layout, setLayout] = useState<"grid" | "list">(() => (localStorage.layout === "list" ? "list" : "grid"));
  const [sidebar, setSidebar] = useState(() => localStorage.sidebar !== "hidden");
  const [openId, setOpenId] = useState<number | null>(null);
  /** An opened screenshot that may lie outside the loaded part of the list. */
  const [guest, setGuest] = useState<Item | null>(null);
  const [zoomed, setZoomed] = useState<Item | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<number>>(new Set());
  const anchor = useRef<number | null>(null);
  const [labels, setLabels] = useState<Labels>({ collections: [], tags: [], saved: [] });
  const [progress, setProgress] = useState<Progress | null>(null);
  const [dropping, setDropping] = useState(false);
  const [touring, setTouring] = useState(false);
  const [overlay, setOverlay] = useState<"palette" | "help" | null>(null);
  /** Screenshots to put into a PDF, in the order shown. */
  const [pdf, setPdf] = useState<number[] | null>(null);
  /** A recording being trimmed. */
  const [trimming, setTrimming] = useState<Item | null>(null);
  /** The window for screenshots from a phone is open. */
  /** The phone window: `true` to get screenshots, or the ones to send. */
  const [phone, setPhone] = useState<true | number[] | false>(false);
  const closePhone = useCallback(() => setPhone(false), []);
  const searchRef = useRef<HTMLInputElement>(null);

  const browsing = !["duplicates", "cleanup", "vault", "settings"].includes(view.page);

  useEffect(() => {
    const next = text.trim();
    const t = setTimeout(() => setSearched(next), next ? DEBOUNCE : 0);
    return () => clearTimeout(t);
  }, [text]);
  useEffect(() => void (localStorage.layout = layout), [layout]);
  useEffect(() => void (localStorage.sidebar = sidebar ? "shown" : "hidden"), [sidebar]);

  const query = useMemo<Query>(
    () => ({
      text: words,
      sort: words ? searchSort : browseSort,
      collectionId: view.page === "collection" ? view.id : null,
      tagId: view.page === "tag" ? view.id : null,
      favorites: view.page === "favorites",
      importedSince: view.page === "recent" ? daysBefore(startOfDay(Date.now()), RECENT_DAYS - 1) : null,
      formats: filters.formats,
      from: later(filters.from, dated?.from),
      to: earlier(filters.to, dated?.to),
    }),
    [words, dated, searchSort, browseSort, view, filters],
  );
  const gallery = useGallery(query, browsing);
  const { items, refresh, remove, patch } = gallery;

  const loadLabels = useCallback(() => void attempt(api.labels()).then((l) => l && setLabels(l)), []);

  const go = useCallback((v: View) => {
    setView(v);
    setSavedId(null);
    setOpenId(null);
    setSelected(new Set());
  }, []);
  const clearSearch = useCallback(() => {
    setText("");
    setFilters(NO_FILTERS);
  }, []);

  /** Opens one screenshot, wherever it is in the library. */
  const showItem = useCallback(async (id: number) => {
    const [item] = (await attempt(api.items([id]))) ?? [];
    if (!item) return;
    setGuest(item);
    setOpenId(id);
  }, []);

  const openSaved = useCallback(
    (saved: SavedSearch) => {
      let q: Partial<SavedQuery> = {};
      try {
        q = JSON.parse(saved.query);
      } catch {
        // An unreadable one still opens its collection or tag.
      }
      const { collectionId, tagId } = saved;
      if (collectionId !== null) go({ page: "collection", id: collectionId });
      else if (tagId !== null) go({ page: "tag", id: tagId });
      else go({ page: q.page ?? "all" });
      setText(q.text ?? "");
      setSearched(q.text ?? "");
      setFilters(upToDate({ ...NO_FILTERS, ...q.filters }));
      if (q.sort) (q.text ? setSearchSort : setBrowseSort)(q.sort);
      setSavedId(saved.id);
    },
    [go],
  );

  // ---- startup and events from the engine

  // The welcome tour, once, at the first start.
  const offered = useRef(false);
  useEffect(() => {
    if (!hook.view || offered.current) return;
    offered.current = true;
    if (!hook.view.settings.tourDone) setTouring(true);
  }, [hook]);
  /** A newer version is being offered, which comes before asking for a star. */
  const [offering, setOffering] = useState(false);
  const startTour = useCallback(() => {
    go({ page: "all" });
    setTouring(true);
  }, [go]);

  useEffect(() => {
    loadLabels();
    void attempt(api.progress()).then((p) => p && setProgress(p));
    let labelTimer: ReturnType<typeof setTimeout> | undefined;
    const showInLibrary = (id: number) => {
      go({ page: "all" });
      clearSearch();
      void showItem(id);
    };
    // The window may have been created to show a certain screenshot.
    const showAsked = () => void api.takeOpening().then((id) => id !== null && showInLibrary(id));
    showAsked();
    const subscriptions = [
      listen<Progress>("progress", (e) => setProgress(e.payload)),
      listen<ImportSummary>("import-finished", (e) => announceImport(e.payload)),
      // Rules may have filed the images that were just processed.
      listen("items-changed", () => {
        labelTimer ??= setTimeout(() => {
          labelTimer = undefined;
          loadLabels();
        }, 800);
      }),
      listen<number>("captured", ({ payload: id }) => {
        showInLibrary(id);
        loadLabels(); // it may have brought a new tag
        toast("Saved to your library");
      }),
      listen<string>("capture-note", (e) => toast(e.payload)),
      listen("show-item", showAsked),
      listen<string>("capture-failed", (e) => toast(e.payload, { bad: true })),
      getCurrentWebview().onDragDropEvent(({ payload }) => {
        setDropping(payload.type === "enter" || payload.type === "over");
        if (payload.type === "drop" && payload.paths.length) void attempt(api.import(payload.paths));
      }),
    ];
    return () => {
      clearTimeout(labelTimer);
      subscriptions.forEach((x) => void x.then((off) => off()));
    };
  }, [loadLabels, go, clearSearch, showItem]);

  // ---- selection

  const openItem =
    openId === null ? undefined : (items.find((i) => i.id === openId) ?? (guest?.id === openId ? guest : undefined));
  const targets = selected.size ? [...selected] : openId !== null ? [openId] : [];
  const change = (id: number, what: Partial<Item>) => {
    patch(id, what);
    setGuest((g) => (g?.id === id ? { ...g, ...what } : g));
  };

  const select = useCallback(
    (id: number, range: boolean) => {
      const from = items.findIndex((i) => i.id === anchor.current);
      const to = items.findIndex((i) => i.id === id);
      setSelected((old) => {
        const next = new Set(old);
        if (range && from >= 0) {
          for (const i of items.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(i.id);
        } else if (!next.delete(id)) next.add(id);
        return next;
      });
      if (!range) anchor.current = id;
    },
    [items],
  );
  const selectAll = async () => {
    const ids = await attempt(api.queryIds(query));
    if (ids) setSelected(new Set(ids));
  };

  const step = useCallback(
    (by: number) => {
      const at = items.findIndex((i) => i.id === (zoomed?.id ?? openId));
      const next = at < 0 ? undefined : items[at + by];
      if (!next) return;
      setOpenId(next.id);
      if (zoomed) setZoomed(next);
    },
    [items, openId, zoomed],
  );
  const zoom = useCallback((id: number) => setZoomed(items.find((i) => i.id === id) ?? null), [items]);
  const closeZoom = useCallback(() => setZoomed(null), []);

  // ---- what the actions do

  const deleteItems = async (ids: number[], managed = true): Promise<number[]> => {
    const answer = await ask({
      title: ids.length === 1 ? "Delete this screenshot?" : `Delete ${plural(ids.length, "screenshot")}?`,
      confirm: "Delete",
      danger: true,
      checkbox: {
        label: ids.length === 1 ? "Move the file to the Recycle Bin" : "Move the files to the Recycle Bin",
        hint: "If off, they only disappear from the library and the files stay on disk.",
        checked: managed,
      },
    });
    const report = answer && (await attempt(api.remove(ids, answer.checked)));
    if (!report) return [];
    remove(report.deleted);
    setOpenId((id) => (id !== null && report.deleted.includes(id) ? null : id));
    setSelected(new Set());
    loadLabels();
    if (report.failed.length)
      void ask({
        title: `${plural(report.failed.length, "file")} could not be deleted`,
        list: report.failed,
        info: true,
      });
    else toast(`${plural(report.deleted.length, "screenshot")} deleted`);
    return report.deleted;
  };

  const toggleFavorite = async (ids: number[]) => {
    const known = new Map((guest ? [guest, ...items] : items).map((i) => [i.id, i.favorite]));
    const on = !ids.every((id) => known.get(id));
    if (!(await succeeds(api.setFavorite(ids, on)))) return;
    ids.forEach((id) => change(id, { favorite: on }));
    if (!on && view.page === "favorites") remove(ids);
    if (ids.length > 1) toast(`${plural(ids.length, "screenshot")} ${on ? "added to" : "removed from"} favorites`);
  };

  const file = async (kind: LabelKind, label: number, name: string, on = true) => {
    const ids = targets;
    if (!(await succeeds(api.assignLabel(kind, label, ids, on)))) return;
    loadLabels();
    const what = ids.length > 1 ? plural(ids.length, "screenshot") : "Screenshot";
    toast(`${what} ${on ? "added to" : "removed from"} ${name}`);
    if (!on && view.page === kind && view.id === label) remove(ids);
  };

  const assign = async (kind: LabelKind, value: string) => {
    const label = value === "new" ? await createLabel(kind) : Number(value);
    const list = label && (await attempt(api.labels()));
    if (!list) return;
    const name = (kind === "collection" ? list.collections : list.tags).find((l) => l.id === label)?.name;
    await file(kind, label, name ?? "");
  };

  const exportSelected = async () => {
    const folder = await open({ directory: true, title: t("Export to folder") });
    if (typeof folder !== "string") return;
    const report = await attempt(api.export([...selected], folder));
    reportJob(report, `${plural(report?.done ?? 0, "image")} exported`);
  };

  const makePdf = () => {
    const shown = new Map(items.map((item, i) => [item.id, i]));
    const at = (id: number) => shown.get(id) ?? Number.MAX_SAFE_INTEGER;
    setPdf([...selected].sort((a, b) => at(a) - at(b)));
  };

  const copyText = async () => {
    const details = await attempt(Promise.all(targets.slice(0, 100).map(api.detail)));
    const found = details?.map((d) => d.ocrText?.trim()).filter(Boolean) ?? [];
    if (!found.length) toast("There is no text to copy", { bad: true });
    else if (await succeeds(api.copyText(found.join("\n\n")))) toast("Text copied");
  };

  /** Copies the table in a picture, ready to paste into a spreadsheet. */
  const copyTable = async (id: number) => {
    const r = await attempt(api.copyTable(id));
    if (r) toast("Table copied", { detail: `${plural(r.rows, "row")}, ${plural(r.columns, "column")}. Paste it into Excel or Google Sheets.` });
  };

  /** Moves screenshots into the vault, opening it first if need be. */
  const moveToVault = async (ids: number[]) => {
    let status = await attempt(api.vaultStatus());
    if (!status) return;
    if (!status.exists) {
      const answer = await ask({
        title: "Make your vault first",
        body: "The vault keeps screenshots encrypted with a password of your own. It takes a moment to set up.",
        confirm: "Set up the vault",
      });
      if (answer) go({ page: "vault" });
      return;
    }
    while (!status.open) {
      const answer = await ask({ title: "Open the vault", body: "Its password, to lock these screenshots away.", input: "", password: true, confirm: "Open" });
      if (!answer) return;
      try {
        status = await api.vaultUnlock(answer.text);
      } catch {
        toast("That is not the password.", { bad: true });
      }
    }
    const moved = await attempt(api.vaultAdd(ids));
    if (!moved) return;
    void refresh();
    setOpenId(null);
    setSelected(new Set());
    loadLabels();
    if (moved.failed.length) await ask({ title: `${plural(moved.failed.length, "screenshot")} stayed in the library`, list: moved.failed, info: true });
    if (moved.done) toast(`${plural(moved.done, "screenshot")} moved to the vault`);
    if (moved.originals.length) {
      const answer = await ask({
        title: moved.originals.length === 1 ? "Delete the original file too?" : `Delete ${plural(moved.originals.length, "original file")} too?`,
        body: "The locked copy is safe in the vault. These readable files are still in their folders, so anyone could open them. Deleted, they are overwritten first and do not go to the Recycle Bin.",
        list: moved.originals.map((p) => [p.split("\\").pop() ?? p, p]),
        confirm: "Delete them for good",
        cancel: "Keep them",
        danger: true,
      });
      if (answer) {
        const failed = await attempt(api.vaultWipeOriginals(moved.originals));
        if (failed?.length) void ask({ title: "Some could not be deleted", list: failed, info: true });
        else if (failed) toast("Originals deleted");
      }
    }
  };

  const rename = async () => {
    if (!openItem) return;
    const { id, filename } = openItem;
    const dot = filename.lastIndexOf(".");
    const managed = (await attempt(api.detail(id)))?.managed;
    const answer = await ask({
      title: "Rename screenshot",
      body: managed === false ? "The file itself keeps its name because it is stored outside ScreenVault." : undefined,
      input: dot > 0 ? filename.slice(0, dot) : filename,
      confirm: "Rename",
    });
    const renamed = answer && (await attempt(api.rename(id, answer.text)));
    if (renamed) change(id, { filename: renamed });
  };

  const filtered = searched !== "" || filters.formats.length > 0 || filters.dateLabel !== "";
  const saveSearch = async () => {
    const answer = await ask({
      title: "Save this search",
      body: "It appears in the sidebar and always shows current results.",
      input: searched || filters.dateLabel || filters.formats.join(", ").toUpperCase(),
      confirm: "Save",
    });
    if (!answer) return;
    const page = view.page === "recent" || view.page === "favorites" ? view.page : "all";
    const remembered: SavedQuery = { text: searched, sort: query.sort, filters, page };
    const id = await attempt(
      api.saveSearch({
        name: answer.text,
        query: JSON.stringify(remembered),
        collectionId: query.collectionId,
        tagId: query.tagId,
      }),
    );
    if (id === undefined) return;
    setSavedId(id);
    loadLabels();
  };

  const random = async () => {
    const ids = await attempt(api.queryIds(browsing ? query : EVERYTHING));
    if (!ids?.length) return;
    if (!browsing) go({ page: "all" });
    void showItem(ids[Math.floor(Math.random() * ids.length)]);
  };

  const resize = (direction: number) => {
    if (!s) return;
    const thumbSize = Math.min(SIZES.max, Math.max(SIZES.min, s.thumbSize + direction * SIZES.step));
    if (thumbSize !== s.thumbSize) adjust({ thumbSize });
  };
  // Stable, so that the gallery's wheel listener is not re-registered on every render.
  const latestResize = useRef(resize);
  latestResize.current = resize;
  const onResize = useCallback((direction: number) => latestResize.current(direction), []);

  const has = targets.length > 0 && browsing;
  const one = browsing ? openItem : undefined;
  /** What each action does right now; those that do not apply at the moment are undefined. */
  const handlers: Partial<Record<ActionId, () => unknown>> = {
    palette: () => setOverlay("palette"),
    help: () => setOverlay("help"),
    search: () => {
      if (!browsing) go({ page: "all" });
      requestAnimationFrame(() => searchRef.current?.select());
    },
    quickFind: () => attempt(api.toggleQuick()),
    settings: () => go({ page: "settings" }),
    capture: () => attempt(api.capture()),
    captureText: () => attempt(api.capture("text")),
    captureTable: () => attempt(api.capture("table")),
    captureEdit: () => attempt(api.capture("edit")),
    captureScroll: () => attempt(api.capture("scroll")),
    captureScreen: () => attempt(api.capture("screen")),
    recordVideo: () => attempt(api.capture("video")),
    recordGif: () => attempt(api.capture("gif")),
    draw: one && !isVideo(one) && !isPdf(one) ? () => attempt(api.edit(one.id)) : undefined,
    importFiles: () => pickAndImport(false),
    importFolder: () => pickAndImport(true),
    fromPhone: () => setPhone(true),
    paste: async () => {
      const id = await attempt(api.pasteImage());
      if (id === undefined) return;
      void showItem(id);
      toast("Image added");
    },
    goAll: () => go({ page: "all" }),
    goRecent: () => go({ page: "recent" }),
    goFavorites: () => go({ page: "favorites" }),
    goDuplicates: () => go({ page: "duplicates" }),
    goCleanup: () => go({ page: "cleanup" }),
    goVault: () => go({ page: "vault" }),
    random,
    favorite: has ? () => toggleFavorite(targets) : undefined,
    copyImage: has
      ? async () => {
          if (await succeeds(api.copyImage(targets[0]))) toast("Copied");
        }
      : undefined,
    copyText: has ? copyText : undefined,
    copySmaller: one && !isVideo(one) && !isPdf(one) ? () => copySmaller(one.id) : undefined,
    copyTable: one && !isVideo(one) && one.fileFormat !== "gif" ? () => copyTable(one.id) : undefined,
    toVault: has ? () => moveToVault(targets) : undefined,
    toPhone: has ? () => setPhone(targets) : undefined,
    trim: one && canTrim(one) ? () => setTrimming(one) : undefined,
    pinItem: one && (() => pinItem(one.id)),
    openFile: one && (() => attempt(api.openFile(one.id))),
    reveal: one && (() => attempt(api.reveal(one.id))),
    rename: one && rename,
    delete: has ? () => deleteItems(targets) : undefined,
    selectAll: browsing ? selectAll : undefined,
    saveSearch: browsing && filtered ? saveSearch : undefined,
    layout: () => setLayout((l) => (l === "grid" ? "list" : "grid")),
    bigger: () => resize(1),
    smaller: () => resize(-1),
    sidebar: () => setSidebar((x) => !x),
    theme: () => {
      const at = THEMES.findIndex((t) => t[0] === s?.theme);
      const [id, name] = THEMES[(at + 1) % THEMES.length];
      void save(withTheme(id));
      toast(`Theme: ${name}`);
    },
  };

  const onKey = (e: KeyboardEvent) => {
    if (document.querySelector("dialog[open], .lightbox")) return;
    const target = e.target as HTMLElement;
    const typing = !!target.closest("input:not([type=checkbox], [type=range]), textarea, select");
    if (e.key === "Escape") {
      if (typing) {
        target.blur();
        if (target === searchRef.current) setText("");
      } else if (selected.size) setSelected(new Set());
      else setOpenId(null);
      return e.preventDefault();
    }
    const combo = comboOf(e);
    if (!combo) return;
    const id = actionFor(combo, keys);
    if (id) {
      // While typing, plain keys write text and the usual editing combinations edit it.
      const editing = typing && (!/^(Ctrl|Alt|Super)\+|^F\d/.test(combo) || /^Ctrl\+[ACVXYZ]$/.test(combo));
      // Copying selected text is what Ctrl+C means everywhere.
      const copying = combo === "Ctrl+C" && !!getSelection()?.toString();
      if (editing || copying) return;
      e.preventDefault(); // even if it does not apply now: the browser must not act on it instead
      if (!e.repeat || id === "bigger" || id === "smaller") void handlers[id]?.();
      return;
    }
    const digit = /^(Shift\+)?([1-9])$/.exec(combo);
    const label = digit && labels.collections[Number(digit[2]) - 1];
    if (label && !typing && has && !e.repeat) {
      void file("collection", label.id, label.name, !digit[1]);
      e.preventDefault();
    }
  };
  const latestKey = useRef(onKey);
  latestKey.current = onKey;
  useEffect(() => {
    const listener = (e: KeyboardEvent) => latestKey.current(e);
    addEventListener("keydown", listener);
    return () => removeEventListener("keydown", listener);
  }, []);

  const commands = (): Command[] => {
    const list: Command[] = [];
    for (const a of ACTIONS) {
      const run = handlers[a.id];
      if (a.id === "palette" || !run) continue;
      list.push({ id: a.id, title: a.title, group: a.group, icon: ACTION_ICONS[a.id], keys: keysFor(a.id, keys), run });
    }
    for (const x of labels.saved)
      list.push({ id: `saved${x.id}`, title: x.name, group: "Saved search", icon: "bookmark", run: () => openSaved(x) });
    for (const kind of ["collection", "tag"] as const) {
      const icon = kind === "collection" ? "folder" : "tag";
      for (const { id, name, color } of kind === "collection" ? labels.collections : labels.tags) {
        if (has)
          list.push({
            id: `add-${kind}${id}`,
            title: `Add to ${name}`,
            group: "This screenshot",
            icon,
            color,
            run: () => file(kind, id, name),
          });
        list.push({ id: `go-${kind}${id}`, title: name, group: kind, icon, color, run: () => go({ page: kind, id }) });
      }
    }
    for (const [id, name] of THEMES)
      list.push({
        id: `theme-${id}`,
        title: `Theme: ${name}`,
        group: "Appearance",
        icon: "palette",
        run: () => save(withTheme(id)),
      });
    return list;
  };

  // ---- render

  const named = (list: { id: number; name: string }[], id: number) => list.find((l) => l.id === id)?.name ?? "";
  let title: string;
  if (savedId !== null) title = named(labels.saved, savedId);
  else if (view.page === "collection") title = named(labels.collections, view.id);
  else if (view.page === "tag") title = named(labels.tags, view.id);
  else title = TITLES[view.page];

  return (
    <div className="app">
      {sidebar && (
        <Sidebar
          onPhone={() => setPhone(true)}
          view={view}
          savedId={savedId}
          labels={labels}
          progress={progress}
          onView={(v) => {
            if (savedId !== null) clearSearch(); // its words and filters belong to the saved search
            go(v);
          }}
          onSaved={openSaved}
          onLabelsChanged={loadLabels}
        />
      )}
      {view.page === "settings" && (
        <Settings hook={hook} tab={tab} onTab={setTab} labels={labels} onLabelsChanged={loadLabels} onTour={startTour} />
      )}
      {view.page === "duplicates" && <Duplicates onZoom={setZoomed} onDelete={deleteItems} />}
      {view.page === "cleanup" && <Cleanup onZoom={setZoomed} onDelete={deleteItems} />}
      {view.page === "vault" && <Vault onChanged={() => void refresh()} />}
      {browsing && (
        <main>
          <Toolbar
            onPhone={() => setPhone(true)}
            title={title}
            text={text}
            onText={(t) => {
              setText(t);
              setSavedId(null); // edited, so no longer the saved one
            }}
            searchRef={searchRef}
            searchKeys={keysFor("search", keys)}
            query={query}
            onSort={words ? setSearchSort : setBrowseSort}
            dated={dated?.label ?? ""}
            onLiteral={() => setLiteral(true)}
            filters={filters}
            onFilters={(f) => {
              setFilters(f);
              setSavedId(null);
            }}
            layout={layout}
            onLayout={setLayout}
            total={gallery.total}
            tooManyToRank={query.sort === "relevance" && gallery.sort !== "relevance" && !gallery.loading}
            onSave={filtered && savedId === null ? saveSearch : undefined}
          />
          {/* The pill floats at the top of the gallery, under the toolbar however tall that is. */}
          <div className="gallery-area">
          {gallery.outdated && (
            <button className="pill" onClick={refresh}>
              New screenshots, show them
            </button>
          )}
          <Gallery
            items={items}
            layout={layout}
            cardSize={s?.thumbSize ?? cachedSettings().thumbSize ?? 208}
            density={s?.density ?? cachedSettings().density ?? "normal"}
            wholeImages={s?.thumbFit === "whole"}
            captions={s?.captions ?? true}
            onResize={onResize}
            sections={gallery.sort === "newest" || gallery.sort === "oldest"}
            matchSections={gallery.matchSections}
            openId={openId}
            selected={selected}
            hasMore={gallery.hasMore}
            atTop={gallery.atTop}
            listKey={JSON.stringify(query)}
            onOpen={setOpenId}
            onZoom={zoom}
            onSelect={select}
            onLoadMore={gallery.loadMore}
            empty={
              gallery.loading ? null : filtered ? (
                <NoMatches onPictures={() => (setTab("text"), go({ page: "settings" }))} />
              ) : (
                <Empty view={view} settings={hook.view} onSettings={hook.show} />
              )
            }
          />
          </div>
          {selected.size > 0 && (
            <div className="actionbar">
              <span>{number(selected.size)} selected</span>
              <button onClick={selectAll}>Select all</button>
              <button className="icon" onClick={() => toggleFavorite(targets)} aria-label="Favorite" title="Favorite">
                <Icon name="star" size={16} />
              </button>
              {(["collection", "tag"] as const).map((kind) => (
                <select
                  key={kind}
                  value=""
                  aria-label={`Add to ${kind}`}
                  onChange={(e) => void assign(kind, e.target.value)}
                >
                  <option value="" disabled hidden>
                    {kind === "collection" ? "Add to collection" : "Add tag"}
                  </option>
                  {(kind === "collection" ? labels.collections : labels.tags).map((l) => (
                    <option key={l.id} value={l.id} translate="no">
                      {l.name}
                    </option>
                  ))}
                  <option value="new">{`New ${kind}…`}</option>
                </select>
              ))}
              <Popover
                label="More actions"
                up
                button={
                  <>
                    <Icon name="more" size={16} />
                    More
                  </>
                }
              >
                {(close) => (
                  <div className="menu">
                    <button onClick={() => (close(), void exportSelected())}>
                      <Icon name="export" size={16} />
                      Export…
                    </button>
                    <button onClick={() => (close(), makePdf())}>
                      <Icon name="file" size={16} />
                      Make a PDF…
                    </button>
                    <button onClick={() => (close(), setPhone([...selected]))}>
                      <Icon name="phone" size={16} />
                      Send to your phone…
                    </button>
                    <button onClick={() => (close(), void moveToVault([...selected]))}>
                      <Icon name="lock" size={16} />
                      Move to the vault…
                    </button>
                  </div>
                )}
              </Popover>
              <button className="danger" onClick={() => deleteItems([...selected])}>
                <Icon name="trash" size={16} />
                Delete…
              </button>
              <button
                className="icon"
                onClick={() => setSelected(new Set())}
                aria-label="Clear selection"
                title="Clear selection"
              >
                <Icon name="close" size={16} />
              </button>
            </div>
          )}
        </main>
      )}
      {one && (
        <Preview
          item={one}
          labels={labels}
          onClose={() => setOpenId(null)}
          onStep={step}
          onZoom={() => setZoomed(one)}
          onDelete={(managed) => void deleteItems([one.id], managed)}
          onRename={() => void rename()}
          onFavorite={() => void toggleFavorite([one.id])}
          onDraw={isVideo(one) || isPdf(one) ? undefined : () => void attempt(api.edit(one.id))}
          onTable={isVideo(one) || one.fileFormat === "gif" ? undefined : () => void copyTable(one.id)}
          onVault={() => void moveToVault([one.id])}
          onPhone={() => setPhone([one.id])}
          onTrim={canTrim(one) ? () => setTrimming(one) : undefined}
          onLabelsChanged={loadLabels}
        />
      )}
      {zoomed && <Lightbox item={zoomed} onClose={closeZoom} onStep={step} />}
      {phone && <PhoneDialog send={phone === true ? undefined : phone} onClose={closePhone} />}
      {trimming && (
        <Trim
          item={trimming}
          onClose={() => setTrimming(null)}
          onDone={(id) => {
            setTrimming(null);
            void showItem(id);
          }}
        />
      )}
      {overlay === "palette" && (
        <Palette
          commands={commands()}
          onSearch={(found) => {
            if (!browsing) go({ page: "all" });
            setText(found);
          }}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "help" && (
        <ShortcutHelp
          custom={keys}
          globals={[
            [s?.captureShortcut ?? "", "Capture screenshot"],
            [s?.printScreen ? "Print Screen" : "", "Capture screenshot"],
            [s?.quickShortcut ?? "", "Quick Find"],
            [s?.pasteShortcut ?? "", "Paste one of your latest screenshots"],
            [s?.textShortcut ?? "", "Copy text from screen"],
            [s?.editShortcut ?? "", "Capture and draw"],
            [s?.scrollShortcut ?? "", "Capture a scrolling page"],
            [s?.recordShortcut ?? "", "Start or stop recording"],
            [s?.screenShortcut ?? "", "Whole screen, at once"],
            [s?.inkShortcut ?? "", "Draw on the screen"],
            [s?.stepsShortcut ?? "", "Make a step guide"],
          ]}
          onEdit={() => {
            setOverlay(null);
            setTab("shortcuts");
            go({ page: "settings" });
          }}
          onClose={() => setOverlay(null)}
        />
      )}
      {pdf && <PdfDialog ids={pdf} onClose={() => setPdf(null)} />}
      {touring && <Tour hook={hook} onClose={() => setTouring(false)} />}
      <Update quiet={touring} version={hook.view?.version} portable={!!hook.view?.portable} onOpen={setOffering} />
      <Thanks hook={hook} quiet={touring || offering || overlay !== null || zoomed !== null} />
      {dropping && (
        <div className="dropzone">
          <div>
            <Icon name="import" size={34} />
            Drop images or folders to import
          </div>
        </div>
      )}
    </div>
  );
}

function announceImport(s: ImportSummary) {
  if (s.origin === "watch") {
    if (s.imported) toast(`${plural(s.imported, "new screenshot")} added`);
    return;
  }
  const skipped = s.skipped ? `, ${number(s.skipped)} already in your library` : "";
  const summary = `${plural(s.imported, "image")} imported${skipped}`;
  if (!s.failed) return toast(summary);
  void ask({
    title: `${plural(s.failed, "file")} could not be imported`,
    body: s.imported || s.skipped ? `${summary}.` : undefined,
    list: s.failures,
    info: true,
  });
}
