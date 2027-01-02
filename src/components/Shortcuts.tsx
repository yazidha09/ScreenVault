import { useState } from "react";
import { type ActionId, ACTIONS, actionFor, comboOf, keysFor, whyNot } from "../actions";
import type { Settings } from "../api";
import { toast } from "../overlays";
import type { SettingsHook } from "../useSettings";
import { Keys } from "./Palette";
import { Field, Group } from "./Settings";

/** A button that listens for the next key combination. */
function Recorder(p: { value: string; read: (e: React.KeyboardEvent) => string | null; onChange: (v: string) => void }) {
  const [recording, setRecording] = useState(false);
  return (
    <button
      className={recording ? "shortcut recording" : "shortcut"}
      onClick={() => setRecording(true)}
      onBlur={() => setRecording(false)}
      onKeyDown={(e) => {
        if (!recording) return;
        e.preventDefault();
        e.stopPropagation();
        e.nativeEvent.stopImmediatePropagation(); // the window's own shortcuts must not run meanwhile
        if (e.key === "Escape") return setRecording(false);
        const combo = p.read(e);
        if (!combo) return;
        setRecording(false);
        p.onChange(combo);
      }}
    >
      {recording ? "Press keys…" : p.value ? <Keys combo={p.value} /> : "Off"}
    </button>
  );
}

/** Global shortcuts are handled by Windows and named after physical keys. */
function globalCombo(e: React.KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta", "AltGraph"].includes(e.key)) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
  const key = e.code.replace(/^(Key|Digit)/, "");
  // A bare letter would be swallowed in every other program.
  if (!mods.some((m) => m !== "Shift") && !/^(F\d+|PrintScreen)$/.test(key)) return null;
  return [...mods, key].join("+");
}

export function GlobalShortcut({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  return (
    <>
      <Recorder value={value} read={globalCombo} onChange={onChange} />
      {value && <button onClick={() => onChange("")}>Turn off</button>}
    </>
  );
}

export function Shortcuts({ hook, s }: { hook: SettingsHook; s: Settings }) {
  const { save } = hook;
  const set = (id: ActionId, combo: string) => {
    const reason = combo && whyNot(combo);
    if (reason) return toast(reason, { bad: true });
    const other = combo ? actionFor(combo, s.shortcuts) : undefined;
    if (other && other !== id) {
      const name = ACTIONS.find((a) => a.id === other)!.title;
      return toast(`Already used for “${name}”`, { bad: true, detail: "Change that one first, or choose other keys." });
    }
    const next = { ...s.shortcuts, [id]: combo };
    if (ACTIONS.find((a) => a.id === id)!.keys === combo) delete next[id];
    void save({ shortcuts: next });
  };
  const reset = (id: ActionId) => {
    const standard = ACTIONS.find((a) => a.id === id)!.keys;
    const other = standard ? actionFor(standard, s.shortcuts) : undefined;
    if (other && other !== id) return set(id, standard); // explains the conflict
    const { [id]: _, ...rest } = s.shortcuts;
    void save({ shortcuts: rest });
  };
  const changed = Object.keys(s.shortcuts).length > 0;
  return (
    <>
      <Group title="In any program">
        <p className="hint">These work everywhere while ScreenVault is running, even when its window is closed.</p>
        <Field name="Capture screenshot" hint={s.printScreen ? "Select an area to save it. The Print Screen key does the same." : "Select an area to save it."}>
          <GlobalShortcut value={s.captureShortcut} onChange={(v) => save({ captureShortcut: v })} />
        </Field>
        <Field name="Whole screen, at once" hint="Saves the screen the pointer is on, with nothing in between. Pressing the screenshot key twice does the same.">
          <GlobalShortcut value={s.screenShortcut} onChange={(v) => save({ screenShortcut: v })} />
        </Field>
        <Field name="Quick Find" hint="Find and copy a screenshot without leaving what you are doing.">
          <GlobalShortcut value={s.quickShortcut} onChange={(v) => save({ quickShortcut: v })} />
        </Field>
        <Field name="Paste a screenshot" hint="Shows your latest screenshots next to the pointer. Pick one to paste it into the program you are in.">
          <GlobalShortcut value={s.pasteShortcut} onChange={(v) => save({ pasteShortcut: v })} />
        </Field>
        <Field name="Copy text from screen" hint="Select an area to copy the text in it.">
          <GlobalShortcut value={s.textShortcut} onChange={(v) => save({ textShortcut: v })} />
        </Field>
        <Field name="Capture and draw" hint="Draw on it or blur parts before it is saved.">
          <GlobalShortcut value={s.editShortcut} onChange={(v) => save({ editShortcut: v })} />
        </Field>
        <Field name="Capture a scrolling page" hint="Scrolls by itself and joins everything into one long picture.">
          <GlobalShortcut value={s.scrollShortcut} onChange={(v) => save({ scrollShortcut: v })} />
        </Field>
        <Field name="Record the screen" hint="Press it again to stop.">
          <GlobalShortcut value={s.recordShortcut} onChange={(v) => save({ recordShortcut: v })} />
        </Field>
        <Field name="Draw on the screen" hint="Draw over anything while it stays live, then take a screenshot with the drawing. Press it again to stop.">
          <GlobalShortcut value={s.inkShortcut} onChange={(v) => save({ inkShortcut: v })} />
        </Field>
        <Field name="Make a step guide" hint="Every click takes a screenshot with a number where you clicked. Press it again to save the guide.">
          <GlobalShortcut value={s.stepsShortcut} onChange={(v) => save({ stepsShortcut: v })} />
        </Field>
      </Group>
      {[...new Set(ACTIONS.map((a) => a.group))].map((g) => (
        <Group key={g} title={g}>
          {ACTIONS.filter((a) => a.group === g).map((a) => {
            const keys = keysFor(a.id, s.shortcuts);
            return (
              <Field key={a.id} name={a.title}>
                {a.id in s.shortcuts && (
                  <button className="quiet" onClick={() => reset(a.id)}>
                    Reset
                  </button>
                )}
                <Recorder value={keys} read={comboOf} onChange={(v) => set(a.id, v)} />
                <button className="quiet" disabled={!keys} onClick={() => set(a.id, "")}>
                  Turn off
                </button>
              </Field>
            );
          })}
        </Group>
      ))}
      <div className="buttons start">
        <button disabled={!changed} onClick={() => save({ shortcuts: {} })}>
          Reset all to standard
        </button>
      </div>
    </>
  );
}
