import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, CANCELLED, type Cursor, type Item, type Query, type Section, type Sort } from "./api";
import { toast } from "./overlays";

const PAGE = 120;
const MAX_PAGE = 500;

export interface Gallery {
  items: Item[];
  /** Where results begin that do not match exactly. */
  matchSections: Section[];
  total: number | null;
  sort: Sort;
  /** First results for the current query have not arrived yet. */
  loading: boolean;
  hasMore: boolean;
  /** New images exist but are not shown, to avoid moving what the user is looking at. */
  outdated: boolean;
  loadMore: () => void;
  refresh: () => void;
  remove: (ids: number[]) => void;
  patch: (id: number, change: Partial<Item>) => void;
  /** The gallery reports whether it is scrolled to the top, where live updates are welcome. */
  atTop: { current: boolean };
}

interface Loaded {
  items: Item[];
  sections: Section[];
  next: Cursor | null;
  sort: Sort;
}

export function useGallery(query: Query, active: boolean): Gallery {
  const [loaded, setLoaded] = useState<Loaded>({ items: [], next: null, sort: query.sort, sections: [] });
  const [total, setTotal] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [outdated, setOutdated] = useState(false);
  const atTop = useRef(true);
  const current = useRef(0);
  const fetchingMore = useRef(false);
  const latest = useRef(loaded);
  latest.current = loaded;

  const load = useCallback(
    async (limit: number) => {
      const request = ++current.current;
      fetchingMore.current = false;
      try {
        const page = await api.search(query, null, limit);
        if (request !== current.current) return;
        setLoaded(page);
        setLoading(false);
        setOutdated(false);
        // Results first; the exact count may take a little longer.
        const n = await api.count(query);
        if (request === current.current) setTotal(n);
      } catch (e) {
        if (request !== current.current || e === CANCELLED) return;
        setLoading(false);
        toast(String(e), { bad: true });
      }
    },
    [query],
  );

  useEffect(() => {
    if (!active) return;
    setLoading(true); // the old results and count stay until new ones arrive, which avoids flicker
    atTop.current = true;
    void load(PAGE);
  }, [load, active]);

  const refresh = useCallback(() => {
    void load(Math.min(MAX_PAGE, Math.max(PAGE, latest.current.items.length)));
  }, [load]);

  const loadMore = useCallback(async () => {
    const { next } = latest.current;
    if (!next || fetchingMore.current) return;
    fetchingMore.current = true;
    const request = current.current;
    try {
      const page = await api.search(query, next, PAGE * 2);
      if (request !== current.current) return;
      setLoaded((l) => {
        const known = new Set(l.items.map((i) => i.id));
        return { ...page, items: [...l.items, ...page.items.filter((i) => !known.has(i.id))] };
      });
    } catch (e) {
      if (e !== CANCELLED && request === current.current) toast(String(e), { bad: true });
    } finally {
      if (request === current.current) fetchingMore.current = false;
    }
  }, [query]);

  const remove = useCallback((ids: number[]) => {
    const gone = new Set(ids);
    setLoaded((l) => ({
      ...l,
      items: l.items.filter((i) => !gone.has(i.id)),
      sections: l.sections.map((s) => ({ ...s, from: l.items.slice(0, s.from).filter((i) => !gone.has(i.id)).length })),
    }));
    setTotal((t) => (t === null ? t : Math.max(0, t - ids.length)));
  }, []);

  const patch = useCallback((id: number, change: Partial<Item>) => {
    setLoaded((l) => ({ ...l, items: l.items.map((i) => (i.id === id ? { ...i, ...change } : i)) }));
  }, []);

  useEffect(() => {
    if (!active) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const added = listen("items-added", () => {
      if (!atTop.current) return setOutdated(true);
      timer ??= setTimeout(() => {
        timer = undefined;
        if (atTop.current) refresh();
        else setOutdated(true);
      }, 400);
    });
    const changed = listen<number[]>("items-changed", async ({ payload }) => {
      const shown = new Set(latest.current.items.map((i) => i.id));
      const ids = payload.filter((id) => shown.has(id));
      if (!ids.length) return;
      const fresh = new Map((await api.items(ids)).map((i) => [i.id, i]));
      setLoaded((l) => ({
        ...l,
        items: l.items.map((i) => {
          const f = fresh.get(i.id);
          return f ? { ...f, snippet: i.snippet } : i;
        }),
      }));
    });
    return () => {
      clearTimeout(timer);
      void added.then((off) => off());
      void changed.then((off) => off());
    };
  }, [active, refresh]);

  return {
    items: loaded.items,
    matchSections: loaded.sections,
    total,
    sort: loaded.sort,
    loading,
    hasMore: loaded.next !== null,
    outdated,
    loadMore,
    refresh,
    remove,
    patch,
    atTop,
  };
}
