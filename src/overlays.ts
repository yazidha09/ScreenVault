/** Toasts and dialogs that any code can raise. Rendered by components/Overlays. */

export interface Toast {
  id: number;
  text: string;
  detail?: string;
  bad?: boolean;
}

export interface DialogRequest {
  title: string;
  body?: string;
  confirm?: string;
  cancel?: string;
  danger?: boolean;
  /** Shows a text field with this initial value. */
  input?: string;
  /** The text field hides what is typed. */
  password?: boolean;
  checkbox?: { label: string; hint?: string; checked: boolean };
  /** A message with only a Close button. */
  info?: boolean;
  list?: [string, string][];
}
export interface DialogResult {
  text: string;
  checked: boolean;
}
export interface OpenDialog extends DialogRequest {
  close: (result: DialogResult | null) => void;
}

interface State {
  toasts: Toast[];
  dialog: OpenDialog | null;
}
let state: State = { toasts: [], dialog: null };
const listeners = new Set<() => void>();

function set(next: Partial<State>) {
  state = { ...state, ...next };
  listeners.forEach((l) => l());
}

export const overlayStore = {
  subscribe(l: () => void) {
    listeners.add(l);
    return () => void listeners.delete(l);
  },
  get: () => state,
};

let nextId = 1;
export function toast(text: string, options: { detail?: string; bad?: boolean } = {}) {
  const id = nextId++;
  set({ toasts: [...state.toasts.slice(-2), { id, text, ...options }] });
  setTimeout(() => dismissToast(id), options.bad ? 9000 : 3500);
}
export function dismissToast(id: number) {
  set({ toasts: state.toasts.filter((t) => t.id !== id) });
}

/** Resolves with the answer, or null if the user backed out. */
export function ask(request: DialogRequest): Promise<DialogResult | null> {
  state.dialog?.close(null);
  return new Promise((resolve) => {
    const close = (result: DialogResult | null) => {
      set({ dialog: null });
      resolve(result);
    };
    set({ dialog: { ...request, close } });
  });
}

/** Runs an action and shows a toast if it fails. Returns undefined on failure. */
export async function attempt<T>(action: Promise<T>): Promise<T | undefined> {
  try {
    return await action;
  } catch (e) {
    toast(String(e), { bad: true });
    return undefined;
  }
}
