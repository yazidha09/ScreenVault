/** Everything that can be run from a shortcut or the command palette, and how keys are written. */

export const ACTIONS = [
  { id: "palette", group: "General", title: "Open command palette", keys: "Ctrl+K" },
  { id: "search", group: "General", title: "Search", keys: "Ctrl+F" },
  { id: "quickFind", group: "General", title: "Open Quick Find window", keys: "" },
  { id: "help", group: "General", title: "Show all shortcuts", keys: "F1" },
  { id: "settings", group: "General", title: "Open settings", keys: "Ctrl+," },

  { id: "capture", group: "Add", title: "Capture screenshot", keys: "Ctrl+N" },
  { id: "captureEdit", group: "Add", title: "Capture and draw", keys: "Ctrl+Shift+N" },
  { id: "captureScreen", group: "Add", title: "Capture the whole screen at once", keys: "" },
  { id: "captureScroll", group: "Add", title: "Capture a scrolling page", keys: "" },
  { id: "recordVideo", group: "Add", title: "Record a video", keys: "" },
  { id: "recordGif", group: "Add", title: "Record a GIF", keys: "" },
  { id: "captureText", group: "Add", title: "Copy text from screen", keys: "Ctrl+T" },
  { id: "captureTable", group: "Add", title: "Copy a table from screen", keys: "" },
  { id: "importFiles", group: "Add", title: "Import images", keys: "Ctrl+O" },
  { id: "importFolder", group: "Add", title: "Import a folder", keys: "Ctrl+Shift+O" },
  { id: "fromPhone", group: "Add", title: "Get screenshots from your phone", keys: "" },
  { id: "paste", group: "Add", title: "Add image from clipboard", keys: "Ctrl+V" },

  { id: "goAll", group: "Go to", title: "All screenshots", keys: "Ctrl+1" },
  { id: "goRecent", group: "Go to", title: "Recently added", keys: "Ctrl+2" },
  { id: "goFavorites", group: "Go to", title: "Favorites", keys: "Ctrl+3" },
  { id: "goDuplicates", group: "Go to", title: "Duplicates", keys: "Ctrl+4" },
  { id: "goCleanup", group: "Go to", title: "Clean up", keys: "Ctrl+5" },
  { id: "goVault", group: "Go to", title: "Vault", keys: "Ctrl+6" },
  { id: "random", group: "Go to", title: "Surprise me with a random one", keys: "Ctrl+R" },

  { id: "favorite", group: "Screenshot", title: "Add to or remove from favorites", keys: "F" },
  { id: "copyImage", group: "Screenshot", title: "Copy image", keys: "Ctrl+C" },
  { id: "copyText", group: "Screenshot", title: "Copy text in image", keys: "Ctrl+Shift+C" },
  { id: "copySmaller", group: "Screenshot", title: "Copy a smaller copy, for chats and e-mail", keys: "" },
  { id: "copyTable", group: "Screenshot", title: "Copy as table, for Excel or Google Sheets", keys: "" },
  { id: "toVault", group: "Screenshot", title: "Move to the vault", keys: "" },
  { id: "toPhone", group: "Screenshot", title: "Send to your phone", keys: "" },
  { id: "trim", group: "Screenshot", title: "Trim a video or GIF", keys: "" },
  { id: "pinItem", group: "Screenshot", title: "Pin to screen", keys: "P" },
  { id: "draw", group: "Screenshot", title: "Draw or blur", keys: "E" },
  { id: "openFile", group: "Screenshot", title: "Open in default app", keys: "Ctrl+Enter" },
  { id: "reveal", group: "Screenshot", title: "Show in folder", keys: "Ctrl+E" },
  { id: "rename", group: "Screenshot", title: "Rename", keys: "F2" },
  { id: "delete", group: "Screenshot", title: "Delete", keys: "Delete" },
  { id: "selectAll", group: "Screenshot", title: "Select all", keys: "Ctrl+A" },

  { id: "saveSearch", group: "View", title: "Save this search", keys: "Ctrl+S" },
  { id: "layout", group: "View", title: "Switch between grid and list", keys: "Ctrl+L" },
  { id: "bigger", group: "View", title: "Larger thumbnails", keys: "Ctrl+=" },
  { id: "smaller", group: "View", title: "Smaller thumbnails", keys: "Ctrl+-" },
  { id: "sidebar", group: "View", title: "Show or hide sidebar", keys: "Ctrl+B" },
  { id: "theme", group: "View", title: "Next theme", keys: "Ctrl+Shift+L" },
] as const;

export type ActionId = (typeof ACTIONS)[number]["id"];

/** Keys that always mean the same, listed in the help but not editable. */
export const FIXED: [string, string][] = [
  ["1 to 9", "Add to the first nine collections"],
  ["Shift+1 to 9", "Remove from them"],
  ["Arrows", "Move between screenshots"],
  ["Enter", "View full size"],
  ["Esc", "Close, clear or go back"],
  ["Ctrl+Wheel", "Thumbnail size"],
];

const SYMBOLS: Record<string, string> = {
  Equal: "=",
  NumpadAdd: "=",
  Minus: "-",
  NumpadSubtract: "-",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Space: "Space",
};

/** "Ctrl+Shift+F" for a key press, or null while only modifiers are held. */
export function comboOf(e: KeyboardEvent | React.KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta", "AltGraph", "Dead"].includes(e.key)) return null;
  let key: string;
  const digit = /^(?:Digit|Numpad)(\d)$/.exec(e.code);
  if (digit) key = digit[1];
  else if (SYMBOLS[e.code]) key = SYMBOLS[e.code];
  // The letter printed on the key, so that shortcuts are right on every keyboard layout.
  else if (/^[a-z]$/i.test(e.key)) key = e.key.toUpperCase();
  else if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else key = e.key;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"];
  return [...mods.filter(Boolean), key].join("+");
}

/** The shortcut in effect for an action; empty if it has none. */
export function keysFor(id: ActionId, custom: Record<string, string>): string {
  return custom[id] ?? ACTIONS.find((a) => a.id === id)!.keys;
}

export function actionFor(combo: string, custom: Record<string, string>): ActionId | undefined {
  return ACTIONS.find((a) => keysFor(a.id, custom) === combo)?.id;
}

/** Reasons a combination cannot be used inside the window. */
export function whyNot(combo: string): string | null {
  if (/^(Shift\+)?\d$/.test(combo)) return "Number keys are used for collections.";
  if (/^(Escape|Enter|Tab|Shift\+Tab|Arrow\w+)$/.test(combo)) return "That key is needed for navigation.";
  if (combo === "Alt+F4") return "Windows uses that to close programs.";
  return null;
}
