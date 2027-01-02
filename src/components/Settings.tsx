import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { type CSSProperties, type ReactNode, useCallback, useEffect, useState } from "react";
import { api, type JobReport, type Labels, type PicturesState, type ProjectPage, type Settings as Values, type Stats } from "../api";
import { bytes, number, plural } from "../format";
import { ask, attempt, toast } from "../overlays";
import { t } from "../i18n";
import type { SettingsHook } from "../useSettings";
import { Icon, type IconName } from "./Icon";
import { Organize } from "./Organize";
import { GlobalShortcut, Shortcuts } from "./Shortcuts";
import { COLORS } from "./Sidebar";

export type Tab = "general" | "appearance" | "shortcuts" | "organize" | "storage" | "text" | "about";

const TABS: [Tab, IconName, string][] = [
  ["general", "gear", "General"],
  ["appearance", "palette", "Appearance"],
  ["shortcuts", "keyboard", "Shortcuts"],
  ["organize", "bolt", "Auto-organize"],
  ["storage", "folder", "Storage and backup"],
  ["text", "eye", "Text and pictures"],
  ["about", "shield", "Help and privacy"],
];

interface Props {
  hook: SettingsHook;
  tab: Tab;
  onTab: (t: Tab) => void;
  labels: Labels;
  onLabelsChanged: () => void;
  onTour: () => void;
}

async function pickFolder(title: string): Promise<string | null> {
  const picked = await open({ directory: true, title: t(title) });
  return typeof picked === "string" ? picked : null;
}

/** Shows the result of a job, listing anything that went wrong. */
export function reportJob(report: JobReport | undefined, done: string) {
  if (!report) return;
  if (!report.failed.length) return toast(done);
  void ask({
    title: `${plural(report.failed.length, "file")} had a problem`,
    body: done,
    list: report.failed,
    info: true,
  });
}

export function Settings({ hook, tab, onTab, labels, onLabelsChanged, onTour }: Props) {
  const view = hook.view;
  if (!view) return <div className="page settings" />;
  return (
    <div className="page settings">
      <header>
        <h1>Settings</h1>
      </header>
      <div className="with-tabs">
        <nav aria-label="Settings sections">
          {TABS.map(([id, icon, name]) => (
            <button key={id} className="nav" aria-current={tab === id} onClick={() => onTab(id)}>
              <Icon name={icon} />
              <span>{name}</span>
            </button>
          ))}
        </nav>
        <div className="scroll" key={tab}>
          {(tab === "general" || tab === "shortcuts") && view.problems.map((p) => (
            <div key={p} className="notice bad">
              <Icon name="warning" />
              <span>{p}</span>
            </div>
          ))}
          {tab === "general" && <General hook={hook} s={view.settings} />}
          {tab === "appearance" && <Appearance hook={hook} s={view.settings} />}
          {tab === "shortcuts" && <Shortcuts hook={hook} s={view.settings} />}
          {tab === "organize" && <Organize labels={labels} onLabelsChanged={onLabelsChanged} />}
          {tab === "storage" && <Storage hook={hook} s={view.settings} />}
          {tab === "text" && <TextTab hook={hook} s={view.settings} />}
          {tab === "about" && <About version={view.version} onTour={onTour} s={view.settings} save={hook.save} />}
        </div>
      </div>
    </div>
  );
}

interface TabProps {
  hook: SettingsHook;
  s: Values;
}

function General({ hook, s }: TabProps) {
  const { save } = hook;
  return (
    <>
      <Group title="Startup">
        <Field name="Language" hint="The language of ScreenVault itself. Searching works in any language.">
          <select value={s.language} onChange={(e) => save({ language: e.target.value })}>
            <option value="">Automatic, like Windows</option>
            <option value="en" translate="no">English</option>
            <option value="fr" translate="no">Français</option>
          </select>
        </Field>
        <Field name="Open with" hint="The page shown when ScreenVault starts.">
          <select value={s.startPage} onChange={(e) => save({ startPage: e.target.value as Values["startPage"] })}>
            <option value="all">All screenshots</option>
            <option value="recent">Recently added</option>
            <option value="favorites">Favorites</option>
          </select>
        </Field>
        <Toggle
          name="Start with Windows"
          hint="Starts quietly in the tray, so shortcuts and watched folders always work."
          on={hook.view!.launchAtLogin}
          set={async (on) => {
            const v = await attempt(api.setLaunchAtLogin(on));
            if (v) hook.show(v);
          }}
        />
        <Toggle
          name="Keep running in the tray"
          hint="Closing the window leaves the shortcuts and watched folders active."
          on={s.keepInTray}
          set={(v) => save({ keepInTray: v })}
        />
      </Group>
      <Group title="Capture">
        <Toggle
          name="Use Print Screen"
          hint="The Print Screen key (Impr écran) opens ScreenVault instead of the Windows tool. Quitting ScreenVault gives the key back to Windows."
          on={s.printScreen}
          set={(v) => save(v ? { printScreen: true, captureTool: "screenVault" } : { printScreen: false })}
        />
        <Field
          name="Capture tool"
          hint="ScreenVault's own opens at once, finds windows, and has a magnifier and color picker."
        >
          <select value={s.captureTool} onChange={(e) =>
              save(e.target.value === "windows" ? { captureTool: "windows", printScreen: false } : { captureTool: "screenVault" })
            }>
            <option value="screenVault">ScreenVault</option>
            <option value="windows">Windows snipping tool</option>
          </select>
        </Field>
        {s.captureTool === "screenVault" && (
          <>
            <Field
              name="Tag with"
              hint="Taken from the window you capture, or capture a part of. Its title is always kept and searchable."
            >
              <select value={s.tagCaptures} onChange={(e) => save({ tagCaptures: e.target.value as Values["tagCaptures"] })}>
                <option value="program">The program's name</option>
                <option value="windowTitle">The window's full title</option>
                <option value="off">Nothing</option>
              </select>
            </Field>
            <Toggle
              name="Remember the web page"
              hint="Screenshots of a browser keep the address of the page, for a Go there button. Read from the address bar once, when you capture, and kept on this computer."
              on={s.rememberPages}
              set={(v) => save({ rememberPages: v })}
            />
            <Toggle
              name="Copy the image"
              hint="Ready to paste right after the capture."
              on={s.copyImageAfterCapture}
              set={(v) => save({ copyImageAfterCapture: v })}
            />
          </>
        )}
        <Toggle
          name="Open the editor"
          hint="Draw on every capture, or blur parts of it, before it is saved."
          on={s.editAfterCapture}
          set={(v) => save({ editAfterCapture: v })}
        />
        <Field
          name="Then show"
          hint={
            s.afterCapture === "pin"
              ? "A small picture in the corner stays on top until you close it. Click it to open the screenshot here, drag it to move it, scroll to make it larger."
              : s.afterCapture === "card"
                ? "A small card appears in the corner for a moment. Click it to open the screenshot here."
                : "Nothing appears. The screenshot is saved all the same."
          }
        >
          <select value={s.afterCapture} onChange={(e) => save({ afterCapture: e.target.value as Values["afterCapture"] })}>
            <option value="pin">A pin in the corner</option>
            <option value="card">A card for a moment</option>
            <option value="nothing">Nothing</option>
          </select>
        </Field>
        <Toggle
          name="Copy its text"
          hint="The text replaces the image on the clipboard. The image is still saved."
          on={s.copyTextAfterCapture}
          set={(v) => save({ copyTextAfterCapture: v })}
        />
        <Field
          name="Timer"
          hint="Time to open a menu before the capture screen appears. Use “Screenshot with timer”, or press D on the capture screen."
        >
          <select value={s.timerSeconds} onChange={(e) => save({ timerSeconds: Number(e.target.value) })}>
            <option value={3}>3 seconds</option>
            <option value={5}>5 seconds</option>
            <option value={10}>10 seconds</option>
          </select>
        </Field>
      </Group>
      <Group title="Screen recording">
        <Field
          name="Size of videos"
          hint={`A minute of the whole screen takes up to about ${videoSize(s.recordFps, s.videoQuality)} MB.`}
        >
          <select
            value={s.videoQuality}
            onChange={(e) => save({ videoQuality: e.target.value as Values["videoQuality"] })}
          >
            <option value="small">Small files</option>
            <option value="normal">Normal</option>
            <option value="high">Best quality</option>
          </select>
        </Field>
        <Field name="Smoothness of videos" hint="More pictures a second also take more space.">
          <select value={s.recordFps} onChange={(e) => save({ recordFps: Number(e.target.value) })}>
            <option value={15}>15 pictures a second</option>
            <option value={30}>30 pictures a second</option>
            <option value={60}>60 pictures a second</option>
          </select>
        </Field>
        <Field
          name="Size of GIFs"
          hint="If one gets larger, it is made smaller after you stop, by using fewer details. Videos look better and take far less space."
        >
          <select value={s.gifSize} onChange={(e) => save({ gifSize: Number(e.target.value) })}>
            <option value={10}>Up to 10 MB, easy to send</option>
            <option value={25}>Up to 25 MB</option>
            <option value={50}>Up to 50 MB, best quality</option>
          </select>
        </Field>
        <Toggle
          name="Record the computer's sound"
          hint="What you hear is in the video."
          on={s.recordSound}
          set={(v) => save({ recordSound: v })}
        />
        <Toggle
          name="Record your microphone"
          hint="Your voice is in the video too, for tutorials. Only while a video is recorded, never for GIFs. Windows shows a microphone icon in the taskbar meanwhile."
          on={s.recordMicrophone}
          set={(v) => save({ recordMicrophone: v })}
        />
        <Toggle
          name="Show the mouse pointer"
          hint="In videos and GIFs."
          on={s.recordPointer}
          set={(v) => save({ recordPointer: v })}
        />
        <Toggle
          name="Show clicks"
          hint="A ring where the mouse clicks: yellow for the left button, blue for the right. Only in the recording, not on your screen."
          on={s.recordClicks}
          set={(v) => save({ recordClicks: v })}
        />
        <Toggle
          name="Show keyboard shortcuts"
          hint="Such as Ctrl + C or Enter, at the bottom of the recording. What you type is never shown, so passwords stay hidden."
          on={s.recordKeys}
          set={(v) => save({ recordKeys: v })}
        />
      </Group>
      <Group title="Automatic import">
        <p className="hint">New images in these folders are added to the library by themselves.</p>
        {s.watchedFolders.map((f) => (
          <Field key={f} name="">
            <code className="selectable">{f}</code>
            <button onClick={() => save({ watchedFolders: s.watchedFolders.filter((x) => x !== f) })}>Remove</button>
          </Field>
        ))}
        <div className="buttons start">
          <button
            onClick={async () => {
              const dir = await pickFolder("Watch a folder for new images");
              if (dir && !s.watchedFolders.includes(dir)) await save({ watchedFolders: [...s.watchedFolders, dir] });
            }}
          >
            <Icon name="plus" size={16} />
            Add folder
          </button>
        </div>
        <Toggle
          name="Search inside PDFs"
          hint="PDFs in these folders join too, scanned ones included. Every page is read, which takes a while for long ones. They stay where they are."
          on={s.searchPdfs}
          set={(v) => save({ searchPdfs: v })}
        />
      </Group>
    </>
  );
}

/** In MB, for a minute of a 1920 x 1080 screen. Rates as in core/video.rs. */
function videoSize(fps: number, quality: Values["videoQuality"]) {
  const bits = 1920 * 1080 * fps * { small: 0.05, normal: 0.1, high: 0.2 }[quality] + 160_000;
  return Math.round((bits * 60) / 8 / 5e6) * 5;
}

export const THEMES: [Values["theme"], string][] = [
  ["dark", "Dark"],
  ["light", "Light"],
  ["silver", "Silver"],
  ["graphite", "Graphite"],
  ["ocean", "Ocean"],
  ["forest", "Forest"],
  ["sunset", "Sunset"],
  ["grape", "Grape"],
  ["arctic", "Arctic"],
  ["rose", "Rose"],
  ["sand", "Sand"],
  ["paper", "Paper"],
  ["midnight", "Midnight"],
  ["contrast", "High contrast"],
  ["system", "Same as Windows"],
];
/** The accent each theme was made with; picking the theme brings it along, and it can be changed after. */
const THEME_ACCENTS: Partial<Record<Values["theme"], string>> = {
  dark: "#7c8cff",
  light: "#5b6cf0",
  ocean: "#3d9bff",
  forest: "#3ccf7d",
  sunset: "#ff7a59",
  grape: "#b388ff",
  arctic: "#88c0d0",
  rose: "#e0517f",
  sand: "#c07a2c",
  paper: "#b8772e",
  midnight: "#7c8cff",
  contrast: "#ffd400",
  silver: "#007aff",
  graphite: "#0a84ff",
};
/** The settings that picking a theme changes. */
export const withTheme = (theme: Values["theme"]): Partial<Values> => ({ theme, ...(THEME_ACCENTS[theme] ? { accent: THEME_ACCENTS[theme] } : {}) });

/** A row of choices, one of them chosen. */
function Choice<T extends string>({ value, options, set }: { value: T; options: [T, string][]; set: (v: T) => void }) {
  return (
    <div className="segmented text" role="group">
      {options.map(([id, name]) => (
        <button key={id} aria-pressed={value === id} onClick={() => set(id)}>
          {name}
        </button>
      ))}
    </div>
  );
}
export const SIZES = { min: 140, max: 360, step: 20 };

function Appearance({ hook, s }: TabProps) {
  const { save, adjust } = hook;
  const accents = ["#7c8cff", ...COLORS];
  return (
    <>
      <Group title="Theme">
        <div className="theme-gallery" role="group" aria-label="Theme">
          {THEMES.map(([id, name]) => (
            <button key={id} data-id={id} aria-pressed={s.theme === id} onClick={() => save(withTheme(id))}>
              <span
                className="mini"
                data-theme={id === "system" ? "dark" : id}
                style={{ "--accent": THEME_ACCENTS[id] ?? s.accent } as CSSProperties}
              >
                <i />
                <span>
                  <b />
                  <b />
                  <b />
                  <b />
                </span>
              </span>
              <span className="label">
                {name}
                {s.theme === id && <Icon name="check" size={15} />}
              </span>
            </button>
          ))}
        </div>
        <Field name="Accent color">
          <div className="swatches">
            {accents.map((c) => (
              <button key={c} style={{ background: c }} aria-label={c} aria-pressed={s.accent === c} onClick={() => save({ accent: c })} />
            ))}
            <label title="Choose any color" className={accents.includes(s.accent) ? "any" : "any on"}>
              <input type="color" value={s.accent} aria-label="Any color" onChange={(e) => adjust({ accent: e.target.value })} />
            </label>
          </div>
        </Field>
      </Group>
      <Group title="Style">
        <Field name="Corners">
          <Choice value={s.corners} options={[["sharp", "Sharp"], ["normal", "Soft"], ["round", "Round"]]} set={(v) => save({ corners: v })} />
        </Field>
        <Field name="Spacing">
          <Choice value={s.density} options={[["compact", "Compact"], ["normal", "Normal"], ["roomy", "Roomy"]]} set={(v) => save({ density: v })} />
        </Field>
        <Field name="Font">
          <Choice value={s.typeface} options={[["standard", "Standard"], ["geometric", "Geometric"]]} set={(v) => save({ typeface: v })} />
        </Field>
        <Toggle name="Background glow" hint="A soft glow of the theme's colors behind the panels." on={s.glow} set={(v) => save({ glow: v })} />
        <Toggle name="Animations" hint="Things slide and fade in. Off, they simply appear." on={s.motion} set={(v) => save({ motion: v })} />
      </Group>
      <Group title="Gallery">
        <Field name="Thumbnail size" hint="Or hold Ctrl and turn the wheel over the gallery.">
          <input
            type="range"
            {...SIZES}
            value={s.thumbSize}
            aria-label="Thumbnail size"
            onChange={(e) => adjust({ thumbSize: Number(e.target.value) })}
          />
        </Field>
        <Field name="Thumbnails show">
          <select value={s.thumbFit} onChange={(e) => save({ thumbFit: e.target.value as Values["thumbFit"] })}>
            <option value="fill">The top of the image, filling the card</option>
            <option value="whole">The whole image</option>
          </select>
        </Field>
        <Toggle name="Names and dates" hint="Turn off for a wall of images." on={s.captions} set={(v) => save({ captions: v })} />
      </Group>
      <Group title="Interface">
        <Field name="Size" hint="Makes text and controls larger or smaller.">
          <select value={s.zoom} onChange={(e) => save({ zoom: Number(e.target.value) })}>
            {[80, 90, 100, 110, 125, 150].map((z) => (
              <option key={z} value={z}>
                {z}%
              </option>
            ))}
          </select>
        </Field>
      </Group>
    </>
  );
}

interface Job {
  name: string;
  done: number;
  total: number;
}

function useStats(): [Stats | null, () => void] {
  const [stats, setStats] = useState<Stats | null>(null);
  const load = useCallback(() => void attempt(api.stats()).then((x) => x && setStats(x)), []);
  useEffect(load, [load]);
  return [stats, load];
}

function Storage({ hook, s }: TabProps) {
  const { save } = hook;
  const cloud = hook.view!.storageCloud;
  const [stats, loadStats] = useStats();
  const [job, setJob] = useState<Job | null>(null);
  useEffect(() => {
    const off = listen<Job>("job", (e) => setJob(e.payload));
    return () => void off.then((f) => f());
  }, []);

  const run = async (work: Promise<JobReport>, done: (r: JobReport) => string) => {
    setJob({ name: "Starting", done: 0, total: 0 });
    const report = await attempt(work);
    setJob(null);
    if (report) reportJob(report, done(report));
    loadStats();
  };

  const changeStorage = async () => {
    const dir = await pickFolder("Where should screenshots be stored?");
    if (!dir || dir === s.storageDir) return;
    const synced = await api.checkFolder(dir);
    const answer = await ask({
      title: "Change storage folder?",
      body: synced
        ? `This folder is synced by ${synced}, so your screenshots would be uploaded to it.`
        : "New screenshots will be saved here.",
      confirm: synced ? "Use it anyway" : "Change folder",
      danger: !!synced,
      checkbox: {
        label: "Move existing screenshots too",
        hint: "Every copy is verified before the old file is removed.",
        checked: true,
      },
    });
    if (!answer || !(await save({ storageDir: dir })) || !answer.checked) return;
    await run(api.relocate(), (r) => `${plural(r.done, "screenshot")} moved`);
  };

  return (
    <>
      <Group title="Storage">
        <Field
          name="Screenshot folder"
          hint={
            cloud ? (
              <span className="warn">Synced by {cloud}: these files leave this device.</span>
            ) : (
              "Originals are kept here as normal files."
            )
          }
        >
          <code className="selectable">{s.storageDir}</code>
          <button onClick={changeStorage} disabled={!!job}>
            Change…
          </button>
        </Field>
        <Field name="Thumbnail cache" hint={stats ? `Using ${bytes(stats.cacheBytes)}` : " "}>
          <code className="selectable">{s.cacheDir}</code>
          <button
            onClick={async () => {
              const dir = await pickFolder("Where should thumbnails be cached?");
              if (dir && (await save({ cacheDir: dir }))) loadStats();
            }}
          >
            Change…
          </button>
          <button
            onClick={async () => {
              if ((await attempt(api.clearCache().then(() => true))) !== true) return;
              toast("Cache cleared", { detail: "Thumbnails are rebuilt as you browse." });
              loadStats();
            }}
          >
            Clear
          </button>
        </Field>
        <Field name="When importing files" hint="Your original files are never changed either way.">
          <select value={s.importMode} onChange={(e) => save({ importMode: e.target.value as Values["importMode"] })}>
            <option value="copy">Copy into the screenshot folder</option>
            <option value="reference">Leave them where they are</option>
          </select>
        </Field>
        <Toggle
          name="Skip identical files"
          hint="Do not import a file whose exact content is already in the library."
          on={s.skipExactDuplicates}
          set={(v) => save({ skipExactDuplicates: v })}
        />
      </Group>
      <Group title="Backup">
        <Field name="Back up library" hint="Copies every image plus the database into a new folder.">
          <button
            disabled={!!job}
            onClick={async () => {
              const dir = await pickFolder("Where should the backup be created?");
              if (dir) await run(api.backup(dir), (r) => `${plural(r.done, "image")} backed up to ${r.folder}`);
            }}
          >
            Create backup…
          </button>
        </Field>
        <Field name="Restore" hint="Adds what is missing from a backup. Nothing in your library is replaced.">
          <button
            disabled={!!job}
            onClick={async () => {
              const dir = await pickFolder("Choose a ScreenVault Backup folder");
              if (dir) await run(api.restore(dir), (r) => `${number(r.done)} restored, ${number(r.skipped)} already here`);
            }}
          >
            Restore…
          </button>
        </Field>
        {job && (
          <div className="job" role="status">
            <span>
              {job.name} {job.total > 0 && `${number(job.done)} of ${number(job.total)}`}
            </span>
            <progress value={job.total ? job.done : undefined} max={job.total || undefined} />
          </div>
        )}
      </Group>
    </>
  );
}

function TextTab({ hook, s }: TabProps) {
  const { save } = hook;
  const [languages, setLanguages] = useState<{ tag: string; name: string }[]>([]);
  const [addable, setAddable] = useState<{ tag: string; name: string }[]>([]);
  const [adding, setAdding] = useState("");
  const [chosen, setChosen] = useState("");
  useEffect(() => {
    void attempt(api.ocrLanguages()).then((l) => l && setLanguages(l));
    void attempt(api.ocrAddable()).then((l) => l && setAddable(l));
  }, []);
  const add = async () => {
    const language = addable.find((l) => l.tag === chosen);
    if (!language) return;
    setAdding(language.name);
    const now = await attempt(api.addOcrLanguage(language.tag));
    setAdding("");
    if (!now) return;
    setLanguages(now);
    setChosen("");
    void attempt(api.ocrAddable()).then((l) => l && setAddable(l));
    toast(`Ready to read ${language.name}`, { detail: "New screenshots are read in it too. To find it in older ones, use Read all again below." });
  };
  return (
    <>
      <Pictures hook={hook} s={s} />
      <Group title="Text recognition">
        <Toggle
          name="Read text in images"
          hint="Uses the recognition built into Windows. Nothing leaves this device."
          on={s.ocrEnabled}
          set={(v) => save({ ocrEnabled: v })}
        />
        <Field
          name="Read text in"
          hint={
            languages.length > 1
              ? `Windows can read ${languages.map((l) => l.name).join(", ")}. Every line is read in the language that makes the most sense of it.`
              : "Windows can only read one language here. Add another below to read text in it, such as French accents or Arabic, Russian or Chinese letters."
          }
        >
          <select value={s.ocrLanguage} disabled={!s.ocrEnabled} onChange={(e) => save({ ocrLanguage: e.target.value })}>
            <option value="">{languages.length > 1 ? "Every language below" : "Same as Windows"}</option>
            {languages.map((l) => (
              <option key={l.tag} value={l.tag}>
                Only {l.name}
              </option>
            ))}
          </select>
        </Field>
        <Field
          name="Add a language"
          hint={
            adding
              ? `Adding ${adding}. Windows asks for permission, then downloads it, which can take a minute.`
              : "Comes from Windows Update, once. Windows asks for permission first."
          }
        >
          <select value={chosen} disabled={!!adding || !s.ocrEnabled} onChange={(e) => setChosen(e.target.value)} aria-label="Language to add">
            <option value="">Choose…</option>
            {addable.map((l) => (
              <option key={l.tag} value={l.tag}>
                {l.name}
              </option>
            ))}
          </select>
          <button disabled={!chosen || !!adding} onClick={() => void add()}>
            {adding ? "Adding…" : "Add"}
          </button>
        </Field>
        <Field name="Existing images" hint="Run recognition again, for example after changing the language.">
          <button
            disabled={!s.ocrEnabled}
            onClick={async () => {
              const n = await attempt(api.queueOcr(false));
              if (n !== undefined) toast(n ? `Reading text in ${plural(n, "image")}` : "Every image has been read already");
            }}
          >
            Read missing
          </button>
          <button
            disabled={!s.ocrEnabled}
            onClick={async () => {
              const ok = await ask({
                title: "Read every image again?",
                body: "Text you edited by hand will be replaced. This can take a while for large libraries.",
                confirm: "Read all again",
              });
              const n = ok && (await attempt(api.queueOcr(true)));
              if (n) toast(`Reading text in ${plural(n, "image")}`);
            }}
          >
            Read all again…
          </button>
        </Field>
      </Group>
      <Group title="Copy text from anywhere">
        <Field name="Shortcut" hint="Select any part of the screen and its text is copied. No image is saved.">
          <GlobalShortcut value={s.textShortcut} onChange={(v) => save({ textShortcut: v })} />
        </Field>
      </Group>
    </>
  );
}

/** Finding screenshots by what they show. Needs a one-time download, which only starts when asked for. */
function Pictures({ hook, s }: TabProps) {
  const [state, setState] = useState<PicturesState | null>(null);
  const [done, setDone] = useState(0);
  const [left, setLeft] = useState(0);
  const load = useCallback(() => void attempt(api.picturesState()).then((x) => x && setState(x)), []);
  useEffect(() => {
    load();
    void api.progress().then((p) => setLeft(p.pendingLooks));
    const subscriptions = [
      listen<number>("pictures-progress", (e) => {
        setDone(e.payload);
        setState((x) => x && { ...x, downloading: true });
      }),
      listen<{ pendingLooks: number }>("progress", (e) => setLeft(e.payload.pendingLooks)),
    ];
    return () => subscriptions.forEach((x) => void x.then((off) => off()));
  }, [load]);
  if (!state) return null;
  const { ready, downloading, size } = state;
  const download = async () => {
    setState({ ...state, downloading: true });
    const error = await api.picturesDownload().then(
      () => "",
      (e) => String(e),
    );
    if (error && error !== "cancelled") toast(error, { bad: true });
    else if (!error) toast("Picture search is ready", { detail: "Your library is being studied in the background." });
    load();
  };
  return (
    <Group title="Picture search">
      <p className="hint">
        Finds screenshots by what they show, even without any text in them. Try “red car”, “forest at night” or the name
        of a game. Works best in English. Everything happens on this device.
      </p>
      {ready ? (
        <>
          <Toggle
            name="Search by what pictures show"
            hint={left > 0 ? `Studying ${plural(left, "more picture")} in the background` : "Every picture has been studied."}
            on={s.pictureSearch}
            set={(v) => hook.save({ pictureSearch: v })}
          />
          <Field name="Downloaded model" hint={`Uses ${bytes(size)} on this device.`}>
            <button
              onClick={async () => {
                await attempt(api.picturesRemove());
                load();
              }}
            >
              Remove
            </button>
          </Field>
        </>
      ) : downloading ? (
        <div className="job" role="status">
          <span>
            Downloading {bytes(done)} of {bytes(size)}
          </span>
          <progress value={done} max={size} />
          <button onClick={() => void attempt(api.picturesCancel())}>Cancel</button>
        </div>
      ) : (
        <Field
          name="One-time download"
          hint={`${bytes(size)} from huggingface.co. Nothing about you or your pictures is sent, and it works offline afterwards.`}
        >
          <button className="primary" onClick={() => void download()}>
            Download
          </button>
        </Field>
      )}
    </Group>
  );
}

/** The short version of PRIVACY.md. */
const PRIVACY: [string, string][] = [
  ["Your pictures stay on this computer.", "Screenshots, their text and your searches are kept in the folders shown under Storage and backup, and nowhere else."],
  ["No account, no tracking, no ads.", "ScreenVault does not count what you do and sends no reports."],
  ["The clipboard is read only when you paste.", "Nothing watches what you copy. The microphone is never used."],
  ["It goes online only for what you can see here.", "Looking for updates on GitHub (can be switched off above), the one-time download for picture search, a link you open, or one of the GitHub buttons."],
  ["One thing we do not control.", "Windows draws this window with Microsoft's WebView2, which connects to Microsoft when the window opens, for its own purposes. Your pictures are not part of that."],
];

function About({ version, onTour, s, save }: { version: string; onTour: () => void; s: Values; save: (p: Partial<Values>) => Promise<unknown> }) {
  const [stats, loadStats] = useStats();
  const [looking, setLooking] = useState(false);
  const page = (p: ProjectPage) => () => void attempt(api.openProject(p));
  const lookNow = async () => {
    setLooking(true);
    const found = await attempt(api.updateCheck(true));
    setLooking(false);
    if (found === null) toast(`ScreenVault ${version} is the newest version.`); // otherwise it is offered with what is new
  };
  return (
    <>
      <Group title="Help">
        <Field name="Welcome tour" hint="Shows again how to take and find screenshots.">
          <button onClick={onTour}>Start the tour</button>
        </Field>
        <Field name="Something does not work?" hint="Opens a short form on GitHub. Only what you write there is sent.">
          <button onClick={page("bug")}>Report a problem</button>
          <button onClick={page("idea")}>Suggest something</button>
        </Field>
        <Field name={`ScreenVault ${version}`} hint="Free and open source. A star on GitHub helps others to find it.">
          <button onClick={page("repo")}>
            <Icon name="star" size={16} />
            Star on GitHub
          </button>
        </Field>
        <Toggle
          name="Look for updates"
          hint="When the window opens, at most once a day. Only GitHub is asked; nothing about you or your pictures is sent. You decide whether to install."
          on={s.checkUpdates}
          set={(v) => void save({ checkUpdates: v })}
        />
        <Field name="">
          <button onClick={lookNow} disabled={looking}>
            {looking ? "Looking…" : "Check now"}
          </button>
        </Field>
      </Group>
      <Group title="Library">
        {stats && (
          <dl className="stats">
            <Stat value={number(stats.screenshots)} name="screenshots" />
            <Stat value={number(stats.withText)} name="with text" />
            <Stat value={bytes(stats.originalBytes)} name="of images" />
            <Stat value={bytes(stats.databaseBytes)} name="database" />
          </dl>
        )}
        {!!stats?.failed && (
          <div className="notice bad">
            <Icon name="warning" />
            <span>{plural(stats.failed, "image")} could not be processed.</span>
            <button
              onClick={async () => {
                await attempt(api.retry(null));
                setTimeout(loadStats, 1500);
              }}
            >
              Try again
            </button>
          </div>
        )}
      </Group>
      <Group title="Privacy">
        <ul className="privacy">
          {PRIVACY.map(([name, text]) => (
            <li key={name}>
              <Icon name="check" size={17} />
              <span>
                <b>{name}</b>
                {text}
              </span>
            </li>
          ))}
        </ul>
        <div className="buttons start">
          <button onClick={page("privacy")}>Read the full privacy page</button>
        </div>
      </Group>
    </>
  );
}

export const Group = ({ title, children }: { title: string; children: ReactNode }) => (
  <section className="group-box">
    <h2>{title}</h2>
    {children}
  </section>
);

export const Field = ({ name, hint, children }: { name: string; hint?: ReactNode; children: ReactNode }) => (
  <div className="field">
    {name && (
      <div>
        {name}
        {hint && <small>{hint}</small>}
      </div>
    )}
    <div className="controls">{children}</div>
  </div>
);

const Toggle = (p: { name: string; hint: string; on: boolean; set: (v: boolean) => void }) => (
  <label className="field">
    <div>
      {p.name}
      <small>{p.hint}</small>
    </div>
    <input type="checkbox" className="switch" role="switch" checked={p.on} onChange={(e) => p.set(e.target.checked)} />
  </label>
);

const Stat = ({ value, name }: { value: string; name: string }) => (
  <div>
    <dd>{value}</dd>
    <dt>{name}</dt>
  </div>
);
