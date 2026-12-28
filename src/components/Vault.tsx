import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useState } from "react";
import { api, type VaultEntry, type VaultStatus, vaultUrl } from "../api";
import { briefDate, bytes, clock, number, plural } from "../format";
import { ask, attempt, toast } from "../overlays";
import { Icon } from "./Icon";

/** Same as in vault.rs. */
const MIN_PASSWORD = 6;

/**
 * The vault: screenshots kept encrypted and out of the library. Made with a password here, opened with it,
 * locked again by itself after a few minutes or when the window closes.
 */
export function Vault({ onChanged }: { onChanged: () => void }) {
  const [status, setStatus] = useState<VaultStatus | null>(null);
  const [entries, setEntries] = useState<VaultEntry[] | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [viewing, setViewing] = useState<VaultEntry | null>(null);
  const [filter, setFilter] = useState("");

  const load = useCallback(async () => {
    const s = await attempt(api.vaultStatus());
    if (!s) return;
    setStatus(s);
    setEntries(s.open ? ((await attempt(api.vaultList())) ?? []) : null);
    setPicked(new Set());
  }, []);
  useEffect(() => void load(), [load]);
  useEffect(() => {
    const off = listen("vault-locked", () => {
      setViewing(null);
      void load();
    });
    return () => void off.then((f) => f());
  }, [load]);

  const shown = useMemo(() => {
    const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
    if (!entries || !words.length) return entries ?? [];
    return entries.filter((e) => {
      const all = [e.filename, e.text ?? "", ...e.tags, ...e.collections].join(" ").toLowerCase();
      return words.every((w) => all.includes(w));
    });
  }, [entries, filter]);

  if (!status) return <div className="page vault" />;
  if (!status.exists) return <Create onDone={load} />;
  if (!status.open) return <Unlock count={status.count} onDone={load} />;

  const toggle = (id: string) => {
    const next = new Set(picked);
    if (!next.delete(id)) next.add(id);
    setPicked(next);
  };
  const takeOut = async () => {
    const moved = await attempt(api.vaultTakeOut([...picked]));
    if (!moved) return;
    if (moved.failed.length) void ask({ title: `${plural(moved.failed.length, "screenshot")} stayed in the vault`, list: moved.failed, info: true });
    else toast(`${plural(moved.done, "screenshot")} back in the library`);
    onChanged();
    void load();
  };
  const remove = async () => {
    const answer = await ask({
      title: picked.size === 1 ? "Delete this screenshot for good?" : `Delete ${plural(picked.size, "screenshot")} for good?`,
      body: "They are deleted from the vault right away. There is no Recycle Bin for them, and no way to get them back.",
      confirm: "Delete for good",
      danger: true,
    });
    if (!answer) return;
    const gone = await attempt(api.vaultDelete([...picked]));
    if (gone !== undefined) toast(`${plural(gone, "screenshot")} deleted`);
    void load();
  };
  const changePassword = async () => {
    const old = await ask({ title: "Your current password", input: "", password: true, confirm: "Next" });
    if (!old) return;
    const next = await ask({
      title: "The new password",
      body: `At least ${MIN_PASSWORD} characters. If you forget it, nobody can open the vault.`,
      input: "",
      password: true,
      confirm: "Next",
    });
    if (!next) return;
    const again = await ask({ title: "The new password once more", input: "", password: true, confirm: "Change it" });
    if (!again) return;
    if (again.text !== next.text) return toast("The two new passwords are not the same.", { bad: true });
    if ((await attempt(api.vaultChangePassword(old.text, next.text).then(() => true))) === true) toast("Password changed");
  };

  return (
    <div className="page vault">
      <header>
        <h1>
          Vault <span className="count">{number(entries?.length ?? status.count)}</span>
        </h1>
        <p>Locked away: out of search, the gallery and the paste picker, and encrypted on the disk. It locks itself after 5 minutes.</p>
        <div className="row">
          <input type="search" value={filter} placeholder="Search in the vault" onChange={(e) => setFilter(e.target.value)} aria-label="Search in the vault" />
          <span className="spacer" />
          <button onClick={() => void changePassword()}>Change password</button>
          <button className="primary" onClick={() => void attempt(api.vaultLock()).then(load)}>
            <Icon name="lock" size={16} />
            Lock
          </button>
        </div>
      </header>
      <div className="scroll">
        {entries?.length === 0 && (
          <div className="empty">
            <Icon name="lock" size={34} />
            <h2>Nothing in the vault yet</h2>
            <p>Select screenshots in your library, such as ID cards, bank details or private chats, and choose Move to the vault.</p>
          </div>
        )}
        {!!entries?.length && shown.length === 0 && <p className="hint">Nothing in the vault matches.</p>}
        {shown.length > 0 && (
          <section className="group">
            {shown.map((e) => (
              <div key={e.id} className={picked.has(e.id) ? "card selected" : "card"}>
                <button className="hit" onClick={() => toggle(e.id)} onDoubleClick={() => setViewing(e)} aria-label={e.filename}>
                  <span className="thumb">
                    <img src={vaultUrl(e.id, true)} alt="" draggable={false} onLoad={(ev) => ev.currentTarget.classList.add("ready")} />
                    {e.duration !== null && (
                      <b>
                        <Icon name="play" size={11} filled />
                        {clock(e.duration)}
                      </b>
                    )}
                  </span>
                  <span className="caption">
                    <span className="name" title={e.filename}>
                      {e.filename}
                    </span>
                    <span className="meta">
                      {briefDate(e.capturedAt)}, {bytes(e.fileSize)}
                    </span>
                  </span>
                </button>
                <input type="checkbox" className="pick" checked={picked.has(e.id)} onChange={() => toggle(e.id)} aria-label={`Select ${e.filename}`} />
              </div>
            ))}
          </section>
        )}
      </div>
      {picked.size > 0 && (
        <div className="actionbar">
          <span>{number(picked.size)} selected</span>
          <button onClick={() => setPicked(new Set())}>Clear</button>
          {picked.size === 1 && (
            <button onClick={() => setViewing(entries?.find((e) => picked.has(e.id)) ?? null)}>
              <Icon name="eye" size={16} />
              Open
            </button>
          )}
          <button onClick={() => void takeOut()}>
            <Icon name="unlock" size={16} />
            Take out
          </button>
          <button className="danger" onClick={() => void remove()}>
            <Icon name="trash" size={16} />
            Delete for good…
          </button>
        </div>
      )}
      {viewing && <View entry={viewing} onClose={() => setViewing(null)} />}
    </div>
  );
}

function View({ entry, onClose }: { entry: VaultEntry; onClose: () => void }) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onClose]);
  return (
    <div className="lightbox" onClick={onClose}>
      {entry.fileFormat === "mp4" ? (
        <video src={vaultUrl(entry.id)} controls autoPlay onClick={(e) => e.stopPropagation()} />
      ) : (
        <img src={vaultUrl(entry.id)} alt={entry.filename} draggable={false} />
      )}
      <button className="icon shut" onClick={onClose} aria-label="Close">
        <Icon name="close" size={22} />
      </button>
    </div>
  );
}

function Create({ onDone }: { onDone: () => void }) {
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);
  const short = password.length < MIN_PASSWORD;
  const differ = again.length > 0 && again !== password;
  const create = async () => {
    setBusy(true);
    const made = await attempt(api.vaultCreate(password));
    setBusy(false);
    if (made) {
      toast("Your vault is ready");
      onDone();
    }
  };
  return (
    <div className="page vault">
      <div className="empty locked">
        <Icon name="lock" size={34} />
        <h2>A locked place for private screenshots</h2>
        <p>
          ID cards, bank details, passwords, private chats. What you move into the vault is encrypted with a password of your own. It leaves
          search, the gallery and the paste picker until you take it out again.
        </p>
        <form
          className="password"
          onSubmit={(e) => {
            e.preventDefault();
            if (!short && again === password) void create();
          }}
        >
          <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="Choose a password" aria-label="Choose a password" autoFocus />
          <input type="password" value={again} onChange={(e) => setAgain(e.target.value)} placeholder="The same once more" aria-label="The same once more" />
          {differ && <small className="bad">The two are not the same.</small>}
          <button className="primary big" disabled={busy || short || again !== password}>
            <Icon name="lock" size={16} />
            Make my vault
          </button>
        </form>
        <p className="warn">
          <b>Remember this password.</b> {`If you forget it, nobody can open the vault, not even the maker of ScreenVault. At least ${MIN_PASSWORD} characters.`}
        </p>
      </div>
    </div>
  );
}

function Unlock({ count, onDone }: { count: number; onDone: () => void }) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [wrong, setWrong] = useState(false);
  const unlock = async () => {
    setBusy(true);
    try {
      await api.vaultUnlock(password);
      onDone();
    } catch {
      setWrong(true);
      setPassword("");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="page vault">
      <div className="empty locked">
        <Icon name="lock" size={34} />
        <h2>The vault is locked</h2>
        <p>{count === 0 ? "It is empty." : `It holds ${plural(count, "screenshot")}.`}</p>
        <form
          className="password"
          onSubmit={(e) => {
            e.preventDefault();
            if (password) void unlock();
          }}
        >
          <input
            type="password"
            value={password}
            onChange={(e) => (setPassword(e.target.value), setWrong(false))}
            placeholder="Password"
            aria-label="Password"
            autoFocus
          />
          {wrong && <small className="bad">That is not the password.</small>}
          <button className="primary big" disabled={busy || !password}>
            <Icon name="unlock" size={16} />
            {busy ? "Opening…" : "Open"}
          </button>
        </form>
      </div>
    </div>
  );
}
