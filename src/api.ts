import { invoke } from "@tauri-apps/api/core";

export type Sort = "relevance" | "newest" | "oldest" | "name" | "size";
export type LabelKind = "collection" | "tag";

export interface Query {
  text: string;
  sort: Sort;
  collectionId: number | null;
  tagId: number | null;
  formats: string[];
  from: number | null;
  to: number | null;
  importedSince: number | null;
  favorites: boolean;
}

export const EVERYTHING: Query = {
  text: "",
  sort: "newest",
  collectionId: null,
  tagId: null,
  formats: [],
  from: null,
  to: null,
  importedSince: null,
  favorites: false,
};

export interface Item {
  id: number;
  filename: string;
  capturedAt: number;
  width: number;
  height: number;
  fileSize: number;
  fileFormat: string;
  status: "pending" | "ocr" | "done" | "failed";
  favorite: boolean;
  /** Length in ms, for recordings. */
  duration: number | null;
  snippet?: string;
  /** Of a PDF, the page the snippet is on, from 1. */
  page?: number;
}

export const isVideo = (i: Item) => i.fileFormat === "mp4";
export const isPdf = (i: Item) => i.fileFormat === "pdf";

/** The text of a PDF keeps its pages apart with this. */
const PAGE_BREAK = "\f";
const PAGE_LINE = /\n*— Page \d+ —\n?/g;
/** That text as it is shown and edited: a line above each page. */
export const pagesShown = (text: string) =>
  text.includes(PAGE_BREAK) ? text.split(PAGE_BREAK).map((p, i) => `— Page ${i + 1} —\n${p}`).join("\n\n") : text;
/** And back, after editing. */
export const pagesKept = (text: string) =>
  text.startsWith("— Page 1 —") ? text.split(PAGE_LINE).slice(1).join(PAGE_BREAK) : text;

/** Something in a picture that can be acted on. */
export interface Fact {
  kind: "link" | "email" | "phone" | "wifi" | "text";
  value: string;
  /** Name of the wireless network. */
  label: string | null;
  fromCode: boolean;
}

export interface Detail extends Item {
  filePath: string;
  importedAt: number;
  ocrText: string | null;
  error: string | null;
  managed: boolean;
  /** Title of the window it was captured from. */
  windowTitle: string | null;
  /** The page a browser showed, to go back to. */
  pageUrl: string | null;
  sourcePath: string | null;
  fileExists: boolean;
  tagIds: number[];
  collectionIds: number[];
  facts: Fact[];
}

/** Opaque position in a result list; pass it back unchanged. */
export type Cursor = { readonly __cursor: unique symbol };
export interface Page {
  items: Item[];
  next: Cursor | null;
  sort: Sort;
  /** Where results begin that do not match exactly, by position in the whole list. */
  sections: Section[];
}
export interface Section {
  from: number;
  /** Misspelt or missing words, or the picture shows what was searched for. */
  reason: "close" | "picture";
}

export interface Label {
  id: number;
  name: string;
  count: number;
  /** Only collections have one. */
  color: string | null;
}
export interface SavedSearch {
  id: number;
  name: string;
  /** JSON written by this interface, see App. */
  query: string;
  collectionId: number | null;
  tagId: number | null;
}
export interface Labels {
  collections: Label[];
  tags: Label[];
  saved: SavedSearch[];
}
export interface Rule {
  id: number;
  words: string;
  kind: LabelKind;
  labelId: number;
  labelName: string;
}
export interface Month {
  year: number;
  month: number;
  from: number;
  to: number;
  count: number;
}
export interface DuplicateReport {
  groups: { exact: boolean; items: Item[] }[];
  totalGroups: number;
  reclaimableBytes: number;
}
export interface Progress {
  importFound: number;
  importDone: number;
  pendingImages: number;
  pendingOcr: number;
  pendingLooks: number;
  paused: boolean;
}
export interface ImportSummary {
  origin: "user" | "watch";
  imported: number;
  skipped: number;
  failed: number;
  failures: [string, string][];
}
export interface Settings {
  storageDir: string;
  cacheDir: string;
  captureShortcut: string;
  importMode: "copy" | "reference";
  skipExactDuplicates: boolean;
  watchedFolders: string[];
  searchPdfs: boolean;
  ocrEnabled: boolean;
  ocrLanguage: string;
  keepInTray: boolean;
  theme: "dark" | "midnight" | "light" | "paper" | "system" | "ocean" | "forest" | "sunset" | "grape" | "arctic" | "rose" | "sand" | "contrast" | "silver" | "graphite";
  accent: string;
  thumbSize: number;
  thumbFit: "fill" | "whole";
  captions: boolean;
  zoom: number;
  corners: "sharp" | "normal" | "round";
  density: "compact" | "normal" | "roomy";
  typeface: "standard" | "geometric";
  glow: boolean;
  motion: boolean;
  startPage: "all" | "recent" | "favorites";
  shortcuts: Record<string, string>;
  quickShortcut: string;
  pasteShortcut: string;
  textShortcut: string;
  captureTool: "screenVault" | "windows";
  tagCaptures: "program" | "windowTitle" | "off";
  rememberPages: boolean;
  copyImageAfterCapture: boolean;
  afterCapture: AfterCapture;
  copyTextAfterCapture: boolean;
  editAfterCapture: boolean;
  /** The Print Screen key opens ScreenVault instead of the Windows tool. */
  printScreen: boolean;
  askedPrintScreen: boolean;
  tourDone: boolean;
  /** Unix ms; 0 until ScreenVault has been used. */
  usedSince: number;
  starNext: number;
  starAsked: number;
  editShortcut: string;
  scrollShortcut: string;
  recordShortcut: string;
  screenShortcut: string;
  inkShortcut: string;
  stepsShortcut: string;
  /** Seconds the timer waits: 3, 5 or 10. */
  timerSeconds: number;
  recordFps: number;
  videoQuality: "small" | "normal" | "high";
  /** Largest size of a GIF in MB. */
  gifSize: number;
  recordSound: boolean;
  recordMicrophone: boolean;
  recordPointer: boolean;
  recordClicks: boolean;
  recordKeys: boolean;
  pictureSearch: boolean;
  checkUpdates: boolean;
  /** Written by the engine only. */
  updateChecked: number;
  updateSkipped: string;
  /** "en", "fr", or empty for the language of Windows. */
  language: string;
}
/** What appears after a capture. */
export type AfterCapture = "pin" | "card" | "nothing";
/** A lighter copy put on the clipboard, in bytes, with its size in pixels. */
export interface Smaller {
  bytes: number;
  before: number;
  width: number;
  height: number;
}
/** The page a phone sends screenshots to: its address and QR code, row by row ("1" dark). */
export interface PhoneSession {
  address: string;
  size: number;
  code: string;
}
/** A link in a picture, in fractions of its width and height. */
export interface Spot {
  x: number;
  y: number;
  w: number;
  h: number;
  url: string;
}
export interface VaultStatus {
  exists: boolean;
  open: boolean;
  count: number;
}
/** A screenshot in the vault, as it was before it was locked. */
export interface VaultEntry {
  id: string;
  addedAt: number;
  filename: string;
  capturedAt: number;
  width: number;
  height: number;
  fileSize: number;
  fileFormat: string;
  duration: number | null;
  text: string | null;
  tags: string[];
  collections: string[];
}
export interface Moved {
  done: number;
  failed: [string, string][];
  /** Readable copies elsewhere, for the user to decide about. */
  originals: string[];
}
export type CleanupReason = "copies" | "codes" | "missing" | "large" | "old";
export interface CleanupGroup {
  reason: CleanupReason;
  ids: number[];
  bytes: number;
}
export interface UpdateFound {
  version: string;
  current: string;
  /** Plain text from the release. */
  notes: string;
}
export type CaptureMode = "image" | "screen" | "timer" | "ink" | "steps" | "edit" | "text" | "table" | "scroll" | "video" | "gif";
export interface DraftInfo {
  number: number;
  width: number;
  height: number;
  /** Just captured, and not saved anywhere yet. */
  fresh: boolean;
  name: string;
}
/** Something private in a picture, and where: see crates/core/src/private.rs. */
export interface PrivateSpot {
  kind: "email" | "phone" | "card" | "iban" | "ip" | "secret";
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface PicturesState {
  ready: boolean;
  downloading: boolean;
  /** Bytes to download. */
  size: number;
}
export interface SettingsView {
  settings: Settings;
  problems: string[];
  storageCloud: string | null;
  launchAtLogin: boolean;
  /** Everything is kept next to the program, which is updated by downloading it again. */
  portable: boolean;
  version: string;
  /** "en" or "fr": the user's choice, or Windows' own language. */
  interfaceLanguage: string;
}
export type ProjectPage = "repo" | "bug" | "idea" | "privacy" | "download";
export interface Stats {
  screenshots: number;
  originalBytes: number;
  withText: number;
  failed: number;
  databaseBytes: number;
  cacheBytes: number;
  formats: [string, number][];
}
export type PageSize = "a4" | "letter" | "picture";
export interface JobReport {
  done: number;
  skipped: number;
  failed: [string, string][];
  folder: string;
}

/** What a superseded search fails with; not an error worth showing. */
export const CANCELLED = "cancelled";

/** Sends a picture as raw pixels, which is much quicker than packing it first. */
const sendPicture = (command: string, p: ImageData) =>
  invoke<void>(command, new Uint8Array(p.data.buffer), {
    headers: { "x-width": String(p.width), "x-height": String(p.height) },
  });

export const api = {
  search: (query: Query, cursor: Cursor | null, limit: number, quick = false) =>
    invoke<Page>("search", { query, cursor, limit, quick }),
  count: (query: Query) => invoke<number>("count", { query }),
  queryIds: (query: Query) => invoke<number[]>("query_ids", { query }),
  items: (ids: number[]) => invoke<Item[]>("items", { ids }),
  detail: (id: number) => invoke<Detail>("detail", { id }),
  timeline: () => invoke<Month[]>("timeline"),
  duplicates: (exact: boolean, distance: number) => invoke<DuplicateReport>("duplicates", { exact, distance }),

  rename: (id: number, name: string) => invoke<string>("rename", { id, name }),
  setFavorite: (ids: number[], on: boolean) => invoke<void>("set_favorite", { ids, on }),
  setText: (id: number, text: string) => invoke<void>("set_text", { id, text }),
  remove: (ids: number[], trashFiles: boolean) =>
    invoke<{ deleted: number[]; failed: [string, string][] }>("delete", { ids, trashFiles }),
  retry: (id: number | null) => invoke<void>("retry", { id }),
  queueOcr: (all: boolean) => invoke<number>("queue_ocr", { all }),

  labels: () => invoke<Labels>("labels"),
  createLabel: (kind: LabelKind, name: string) => invoke<number>("label_create", { kind, name }),
  renameLabel: (kind: LabelKind, id: number, name: string) => invoke<void>("label_rename", { kind, id, name }),
  deleteLabel: (kind: LabelKind, id: number) => invoke<void>("label_delete", { kind, id }),
  assignLabel: (kind: LabelKind, label: number, ids: number[], on: boolean) =>
    invoke<void>("label_assign", { kind, label, ids, on }),

  setColor: (id: number, color: string | null) => invoke<void>("label_color", { id, color }),
  saveSearch: (search: Omit<SavedSearch, "id">) => invoke<number>("saved_create", { search }),
  deleteSearch: (id: number) => invoke<void>("saved_delete", { id }),
  rules: () => invoke<Rule[]>("rules"),
  ruleCount: (words: string) => invoke<number>("rule_count", { words }),
  createRule: (words: string, kind: LabelKind, label: number, existing: boolean) =>
    invoke<number>("rule_create", { words, kind, label, existing }),
  deleteRule: (id: number) => invoke<void>("rule_delete", { id }),

  import: (paths: string[]) => invoke<void>("import", { paths }),
  capture: (mode: CaptureMode = "image") => invoke<void>("capture", { mode }),
  edit: (id: number) => invoke<void>("edit", { id }),
  editorDraft: () => invoke<DraftInfo | null>("editor_draft"),
  editorReady: () => invoke<void>("editor_ready"),
  editorSave: (p: ImageData) => sendPicture("editor_save", p),
  editorCopy: (p: ImageData) => sendPicture("editor_copy", p),
  /** E-mail addresses, phone numbers and the like in the picture being edited. */
  editorPrivate: () => invoke<PrivateSpot[]>("editor_private"),
  editorClose: (keep: boolean) => invoke<void>("editor_close", { keep }),
  openFact: (f: Fact) => invoke<void>("open_fact", { kind: f.kind, value: f.value }),
  /** Opens a web address in the browser; only http and https ones. */
  openLink: (url: string) => invoke<void>("open_fact", { kind: "link", value: url }),
  linkSpots: (id: number) => invoke<Spot[]>("link_spots", { id }),
  phoneStart: () => invoke<PhoneSession>("phone_start"),
  /** The same page, with these screenshots ready to be saved on the phone. */
  phoneShare: (ids: number[]) => invoke<PhoneSession>("phone_share", { ids }),
  phoneStop: () => invoke<void>("phone_stop"),
  toggleQuick: () => invoke<void>("toggle_quick"),
  hideQuick: () => invoke<void>("hide_quick"),
  takeOpening: () => invoke<number | null>("take_opening"),
  showInMain: (id: number) => invoke<void>("show_in_main", { id }),
  pasteImage: () => invoke<number>("paste_image"),
  copyImage: (id: number) => invoke<void>("copy_image", { id }),
  copyText: (text: string) => invoke<void>("copy_text", { text }),
  pinItem: (id: number) => invoke<void>("pin_item", { id }),
  pdfPages: (id: number) => invoke<number>("pdf_pages", { id }),
  ocrAddable: () => invoke<{ tag: string; name: string }[]>("ocr_addable"),
  addOcrLanguage: (tag: string) => invoke<{ tag: string; name: string }[]>("add_ocr_language", { tag }),
  pastePick: (id: number, paste: boolean) => invoke<void>("paste_pick", { id, paste }),
  hidePaste: () => invoke<void>("hide_paste"),
  copySmaller: (id: number) => invoke<Smaller>("copy_smaller", { id }),
  copyTable: (id: number) => invoke<{ rows: number; columns: number }>("copy_table", { id }),
  cleanup: () => invoke<CleanupGroup[]>("cleanup_suggestions"),
  /** A copy of the part from `from` to `to` ms; resolves with its id. */
  trim: (id: number, from: number, to: number) => invoke<number>("trim", { id, from, to }),
  gifLength: (id: number) => invoke<number>("gif_length", { id }),
  vaultStatus: () => invoke<VaultStatus>("vault_status"),
  vaultCreate: (password: string) => invoke<VaultStatus>("vault_create", { password }),
  vaultUnlock: (password: string) => invoke<VaultStatus>("vault_unlock", { password }),
  vaultLock: () => invoke<void>("vault_lock"),
  vaultList: () => invoke<VaultEntry[]>("vault_list"),
  vaultAdd: (ids: number[]) => invoke<Moved>("vault_add", { ids }),
  vaultWipeOriginals: (paths: string[]) => invoke<[string, string][]>("vault_wipe_originals", { paths }),
  vaultTakeOut: (ids: string[]) => invoke<Moved>("vault_take_out", { ids }),
  vaultDelete: (ids: string[]) => invoke<number>("vault_delete", { ids }),
  vaultChangePassword: (old: string, next: string) => invoke<void>("vault_change_password", { old, new: next }),
  reveal: (id: number) => invoke<void>("reveal", { id }),
  openFile: (id: number) => invoke<void>("open_file", { id }),

  picturesState: () => invoke<PicturesState>("pictures_state"),
  picturesDownload: () => invoke<void>("pictures_download"),
  picturesCancel: () => invoke<void>("pictures_cancel"),
  picturesRemove: () => invoke<void>("pictures_remove"),
  picturesWarm: () => invoke<void>("pictures_warm"),

  openProject: (page: ProjectPage) => invoke<void>("open_project", { page }),
  /** `asked`: the user wants to know now, and to hear about problems. */
  updateCheck: (asked: boolean) => invoke<UpdateFound | null>("update_check", { asked }),
  updateAnswer: (skip: boolean) => invoke<void>("update_answer", { skip }),
  updateInstall: () => invoke<void>("update_install"),
  /** Colors the title bar like the background behind the panels. */
  paintFrame: (color: string) => invoke<void>("paint_frame", { color }),

  settings: () => invoke<SettingsView>("get_settings"),
  saveSettings: (settings: Settings) => invoke<SettingsView>("update_settings", { settings }),
  setLaunchAtLogin: (on: boolean) => invoke<SettingsView>("set_launch_at_login", { on }),
  checkFolder: (path: string) => invoke<string | null>("check_folder", { path }),
  screenshotsFolder: () => invoke<string | null>("screenshots_folder"),
  stats: () => invoke<Stats>("stats"),
  clearCache: () => invoke<void>("clear_cache"),
  progress: () => invoke<Progress>("progress"),
  setPaused: (paused: boolean) => invoke<void>("set_paused", { paused }),
  ocrLanguages: () => invoke<{ tag: string; name: string }[]>("ocr_languages"),

  backup: (parent: string) => invoke<JobReport>("backup", { parent }),
  restore: (folder: string) => invoke<JobReport>("restore", { folder }),
  export: (ids: number[], folder: string) => invoke<JobReport>("export", { ids, folder }),
  makePdf: (ids: number[], path: string, page: PageSize) => invoke<JobReport>("make_pdf", { ids, path, page }),
  relocate: () => invoke<JobReport>("relocate"),
};

const media = navigator.userAgent.includes("Windows") ? "http://sv.localhost" : "sv://localhost";
export const thumbUrl = (id: number) => `${media}/thumb/${id}`;
export const fullUrl = (id: number) => `${media}/full/${id}`;
/** A page of a PDF, from 1. */
export const pageUrl = (id: number, page: number) => `${media}/page/${id}/${page}`;
/** A picture in the vault, or its thumbnail. Only while it is open. */
export const vaultUrl = (id: string, thumb = false) => `${media}/${thumb ? "vault-thumb" : "vault"}/${id}`;
export const draftUrl = (n: number) => `${media}/draft/${n}`;
