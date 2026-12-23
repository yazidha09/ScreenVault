import { useCallback, useEffect, useState } from "react";
import { api, type LabelKind, type Labels, type Rule } from "../api";
import { t } from "../i18n";
import { plural } from "../format";
import { attempt, toast } from "../overlays";
import { Icon } from "./Icon";
import { Group } from "./Settings";
import { createLabel } from "./Sidebar";

/** Starting points. A missing collection is created when its idea is used. */
/** In the language of the interface: the words are looked for in screenshots, which are in it too. */
const IDEAS: [string, string][] = (
  [
    ["Purchases", "invoice, receipt, order confirmation, total paid"],
    ["Programming", "exception, traceback, npm, git commit, undefined"],
    ["University", "lecture, exam, semester, assignment"],
    ["Gaming", "victory, game over, achievement, quest"],
  ] as [string, string][]
).map(([name, words]) => [t(name), t(words)]);

export function Organize({ labels, onLabelsChanged }: { labels: Labels; onLabelsChanged: () => void }) {
  const [rules, setRules] = useState<Rule[]>([]);
  const [words, setWords] = useState("");
  const [target, setTarget] = useState("");
  const [existing, setExisting] = useState(true);
  const [matches, setMatches] = useState<number | null>(null);

  const load = useCallback(() => void attempt(api.rules()).then((r) => r && setRules(r)), []);
  useEffect(load, [load, labels]);
  useEffect(() => {
    if (!words.trim()) return setMatches(null);
    let current = true;
    const t = setTimeout(() => void attempt(api.ruleCount(words)).then((n) => current && setMatches(n ?? null)), 150);
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [words]);

  const ideas = IDEAS.flatMap(([name, text]) => {
    const label = labels.collections.find((c) => c.name === name);
    const used = label && rules.some((r) => r.kind === "collection" && r.labelId === label.id);
    return used ? [] : [{ name, id: label?.id, text }];
  });

  const add = async () => {
    const [kind, id] = target.split(":") as [LabelKind, string];
    const filed = await attempt(api.createRule(words, kind, Number(id), existing));
    if (filed === undefined) return;
    toast("Rule added", { detail: filed ? `${plural(filed, "screenshot")} filed` : undefined });
    setWords("");
    load();
    onLabelsChanged();
  };

  return (
    <>
      <Group title="Rules">
        <p className="hint">
          When a new screenshot contains certain words, it is filed by itself. Separate alternatives with commas: “invoice,
          total paid” means the word “invoice”, or both “total” and “paid”.
        </p>
        {rules.map((r) => (
          <div className="rule" key={r.id}>
            <span>
              {r.words.split(", ").map((w) => (
                <span className="chip" key={w}>
                  {w}
                </span>
              ))}
            </span>
            <Icon name="right" size={15} />
            <span className="target">
              <Icon name={r.kind === "collection" ? "folder" : "tag"} size={16} />
              {r.labelName}
            </span>
            <button
              className="icon"
              aria-label={`Delete rule for ${r.labelName}`}
              title="Delete rule. Screenshots it filed stay where they are."
              onClick={async () => {
                await attempt(api.deleteRule(r.id));
                load();
              }}
            >
              <Icon name="trash" size={16} />
            </button>
          </div>
        ))}
        <form
          className="rule-form"
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
        >
          <label>
            If it contains
            <input value={words} placeholder="invoice, receipt, total paid" onChange={(e) => setWords(e.target.value)} />
          </label>
          <label>
            add it to
            <select
              value={target}
              onChange={async (e) => {
                const value = e.target.value;
                if (!value.startsWith("new:")) return setTarget(value);
                const kind = value.slice(4) as LabelKind;
                const id = await createLabel(kind);
                if (id === undefined) return;
                onLabelsChanged();
                setTarget(`${kind}:${id}`);
              }}
            >
              <option value="" disabled hidden>
                Choose…
              </option>
              <optgroup label="Collections">
                {labels.collections.map((l) => (
                  <option key={l.id} value={`collection:${l.id}`} translate="no">
                    {l.name}
                  </option>
                ))}
                <option value="new:collection">New collection…</option>
              </optgroup>
              <optgroup label="Tags">
                {labels.tags.map((l) => (
                  <option key={l.id} value={`tag:${l.id}`} translate="no">
                    {l.name}
                  </option>
                ))}
                <option value="new:tag">New tag…</option>
              </optgroup>
            </select>
          </label>
          <button className="primary" disabled={!words.trim() || !target}>
            Add rule
          </button>
          <label className="check">
            <input type="checkbox" checked={existing} onChange={(e) => setExisting(e.target.checked)} />
            <span>
              Also file screenshots I already have
              {matches !== null && <small>{matches ? `${plural(matches, "screenshot")} would match` : "None match yet"}</small>}
            </span>
          </label>
        </form>
      </Group>
      {ideas.length > 0 && (
        <Group title="Ideas">
          {ideas.map(({ name, id, text }) => (
            <div className="rule" key={name}>
              <span>
                {text.split(", ").map((w) => (
                  <span className="chip" key={w}>
                    {w}
                  </span>
                ))}
              </span>
              <Icon name="right" size={15} />
              <span className="target">
                <Icon name="folder" size={16} />
                {name}
              </span>
              <button
                title={id === undefined ? `Also creates the collection ${name}` : undefined}
                onClick={async () => {
                  const target = id ?? (await attempt(api.createLabel("collection", name)));
                  if (target === undefined) return;
                  if (id === undefined) onLabelsChanged();
                  setWords(text);
                  setTarget(`collection:${target}`);
                }}
              >
                Use
              </button>
            </div>
          ))}
        </Group>
      )}
    </>
  );
}
