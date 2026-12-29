import { api, type Label, type LabelKind, type Labels, type Progress, type SavedSearch } from "../api";
import { number, plural } from "../format";
import { ask, attempt } from "../overlays";
import { Icon, type IconName } from "./Icon";
import { Popover } from "./Popover";

export type Page = "all" | "recent" | "favorites" | "duplicates" | "cleanup" | "vault" | "settings";
export type View = { page: Page } | { page: "collection" | "tag"; id: number };

interface Props {
  view: View;
  /** The saved search being shown, if any. */
  savedId: number | null;
  labels: Labels;
  progress: Progress | null;
  onView: (v: View) => void;
  onSaved: (s: SavedSearch) => void;
  onLabelsChanged: () => void;
  /** Opens the window that takes screenshots from a phone. */
  onPhone: () => void;
}

export const COLORS = ["#ff6b6b", "#ff9f43", "#f7d046", "#4cd18a", "#3ecfd5", "#5b9dff", "#a583ff", "#ff7ac6"];

export async function createLabel(kind: LabelKind): Promise<number | undefined> {
  const answer = await ask({ title: `New ${kind}`, input: "", confirm: "Create" });
  return answer ? attempt(api.createLabel(kind, answer.text)) : undefined;
}

export function Sidebar({ view, savedId, labels, progress, onView, onSaved, onLabelsChanged, onPhone }: Props) {
  const item = (page: Page, icon: IconName, text: string) => (
    <button className="nav" data-page={page} aria-current={savedId === null && view.page === page} onClick={() => onView({ page })}>
      <Icon name={icon} />
      <span>{text}</span>
    </button>
  );
  const section = (kind: LabelKind, title: string, list: Label[]) => (
    <section>
      <header>
        <h3>{title}</h3>
        <button
          className="icon"
          title={`New ${kind}`}
          aria-label={`New ${kind}`}
          onClick={async () => {
            if ((await createLabel(kind)) !== undefined) onLabelsChanged();
          }}
        >
          <Icon name="plus" size={15} />
        </button>
      </header>
      {list.map((l, i) => (
        <LabelRow
          key={l.id}
          kind={kind}
          label={l}
          digit={kind === "collection" && i < 9 ? i + 1 : null}
          current={savedId === null && view.page === kind && view.id === l.id}
          onOpen={() => onView({ page: kind, id: l.id })}
          onChanged={onLabelsChanged}
          onDeleted={() => {
            if (view.page === kind && view.id === l.id) onView({ page: "all" });
            onLabelsChanged();
          }}
        />
      ))}
      {!list.length && <p className="hint">None yet</p>}
    </section>
  );
  return (
    <nav className="sidebar" aria-label="Library">
      <div className="brand">
        <Logo />
        ScreenVault
      </div>
      {item("all", "grid", "All screenshots")}
      {item("recent", "clock", "Recently added")}
      {item("favorites", "star", "Favorites")}
      {item("duplicates", "layers", "Duplicates")}
      {item("cleanup", "broom", "Clean up")}
      {item("vault", "lock", "Vault")}
      <button className="nav" data-page="phone" onClick={onPhone}>
        <Icon name="phone" />
        <span>From your phone</span>
      </button>
      <div className="scroll">
        {labels.saved.length > 0 && (
          <section>
            <header>
              <h3>Saved searches</h3>
            </header>
            {labels.saved.map((s) => (
              <div className="label-row" key={s.id}>
                <button className="nav" aria-current={savedId === s.id} onClick={() => onSaved(s)}>
                  <Icon name="bookmark" />
                  <span translate="no">{s.name}</span>
                </button>
                <Popover className="icon" label={`Options for ${s.name}`} button={<Icon name="more" size={16} />}>
                  {(close) => (
                    <div className="menu">
                      <button
                        className="danger-text"
                        onClick={async () => {
                          close();
                          await attempt(api.deleteSearch(s.id));
                          if (savedId === s.id) onView({ page: "all" });
                          onLabelsChanged();
                        }}
                      >
                        Delete
                      </button>
                    </div>
                  )}
                </Popover>
              </div>
            ))}
          </section>
        )}
        {section("collection", "Collections", labels.collections)}
        {section("tag", "Tags", labels.tags)}
      </div>
      <Processing progress={progress} />
      {item("settings", "gear", "Settings")}
    </nav>
  );
}

/** The app icon, drawn in the chosen accent color. */
function Logo() {
  return (
    <svg className="logo" viewBox="64 64 896 896" aria-hidden="true">
      <rect className="tile" x="64" y="64" width="896" height="896" rx="208" />
      <path
        className="mark"
        d="M264 392v-72a56 56 0 0 1 56-56h72M632 264h72a56 56 0 0 1 56 56v72M760 632v72a56 56 0 0 1-56 56h-72M392 760h-72a56 56 0 0 1-56-56v-72M566 566l88 88"
      />
      <circle className="mark" cx="488" cy="488" r="104" style={{ strokeWidth: 60 }} />
    </svg>
  );
}

function LabelRow(props: {
  kind: LabelKind;
  label: Label;
  digit: number | null;
  current: boolean;
  onOpen: () => void;
  onChanged: () => void;
  onDeleted: () => void;
}) {
  const { kind, label } = props;
  const rename = async () => {
    const answer = await ask({ title: `Rename ${kind}`, input: label.name, confirm: "Rename" });
    if (!answer || answer.text === label.name) return;
    await attempt(api.renameLabel(kind, label.id, answer.text));
    props.onChanged();
  };
  const remove = async () => {
    const answer = await ask({
      title: `Delete “${label.name}”?`,
      body: `Only the ${kind} and its rules are deleted. ${label.count ? `Its ${plural(label.count, "screenshot")} will stay in your library.` : ""}`,
      confirm: "Delete",
      danger: true,
    });
    if (!answer) return;
    await attempt(api.deleteLabel(kind, label.id));
    props.onDeleted();
  };
  const paint = async (color: string | null) => {
    await attempt(api.setColor(label.id, color));
    props.onChanged();
  };
  return (
    <div className="label-row">
      <button
        className="nav"
        aria-current={props.current}
        onClick={props.onOpen}
        title={props.digit ? `Press ${props.digit} to add the selected screenshots` : undefined}
      >
        <span className="tint" style={{ color: label.color ?? undefined }}>
          <Icon name={kind === "collection" ? "folder" : "tag"} filled={!!label.color} />
        </span>
        <span translate="no">{label.name}</span>
        <small>{label.count > 0 && number(label.count)}</small>
      </button>
      <Popover className="icon" label={`Options for ${label.name}`} button={<Icon name="more" size={16} />}>
        {(close) => (
          <div className="menu">
            {kind === "collection" && (
              <div className="swatches small">
                {COLORS.map((c) => (
                  <button
                    key={c}
                    style={{ background: c }}
                    aria-label={`Color ${c}`}
                    aria-pressed={label.color === c}
                    onClick={() => (close(), void paint(label.color === c ? null : c))}
                  />
                ))}
              </div>
            )}
            <button onClick={() => (close(), void rename())}>Rename</button>
            <button className="danger-text" onClick={() => (close(), void remove())}>
              Delete
            </button>
          </div>
        )}
      </Popover>
    </div>
  );
}

function Processing({ progress: p }: { progress: Progress | null }) {
  if (!p) return null;
  const importing = p.importFound > p.importDone;
  const left = p.pendingImages + p.pendingOcr + p.pendingLooks;
  if (!importing && !left) return null;
  let text: string;
  if (p.paused) text = `Paused, ${number(left)} left`;
  else if (importing) text = `Importing ${number(p.importDone)} of ${number(p.importFound)}`;
  else if (p.pendingImages) text = `Preparing ${plural(p.pendingImages, "image")}`;
  else if (p.pendingOcr) text = `Reading text in ${plural(p.pendingOcr, "image")}`;
  else text = `Studying ${plural(p.pendingLooks, "picture")}`;
  return (
    <div className="processing" role="status">
      <span className={p.paused ? "dot" : "dot live"} />
      <span>{text}</span>
      <button
        className="icon"
        title={p.paused ? "Resume" : "Pause"}
        aria-label={p.paused ? "Resume processing" : "Pause processing"}
        onClick={() => attempt(api.setPaused(!p.paused))}
      >
        <Icon name={p.paused ? "play" : "pause"} size={15} />
      </button>
    </div>
  );
}
