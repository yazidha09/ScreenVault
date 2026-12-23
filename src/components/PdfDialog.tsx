import { save } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import { useEffect, useRef, useState } from "react";
import { api, type PageSize } from "../api";
import { plural } from "../format";
import { attempt, toast } from "../overlays";
import { Icon } from "./Icon";
import { reportJob } from "./Settings";

const SIZES: [PageSize, string, string][] = [
  ["a4", "A4", "Usual paper in most countries. Long pages continue on the next page."],
  ["letter", "Letter", "Usual paper in the United States and Canada."],
  ["picture", "Same size as each picture", "Nothing is shrunk or cut. Best for reading on screen."],
];

const today = () => new Date().toISOString().slice(0, 10);

/** Puts the selected screenshots into one PDF file, in the order they are shown. */
export function PdfDialog({ ids, onClose }: { ids: number[]; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [page, setPage] = useState<PageSize>(() => (SIZES.some((s) => s[0] === localStorage.pdfPage) ? localStorage.pdfPage : "a4"));
  const [busy, setBusy] = useState(false);
  useEffect(() => ref.current?.showModal(), []);

  const make = async () => {
    localStorage.pdfPage = page;
    const path = await save({
      title: t("Save the PDF"),
      defaultPath: t(`Screenshots ${today()}.pdf`),
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!path) return;
    setBusy(true);
    const report = await attempt(api.makePdf(ids, path, page));
    setBusy(false);
    if (!report) return;
    onClose();
    const left = report.skipped ? `. ${plural(report.skipped, "video")} left out: videos cannot go into a PDF` : "";
    if (report.failed.length) reportJob(report, `The PDF has ${plural(report.done, "picture")}${left}.`);
    else toast(`PDF saved with ${plural(report.done, "picture")}`, { detail: `${path}${left}` });
  };

  return (
    <dialog
      ref={ref}
      className="pdf"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onClose();
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void make();
        }}
      >
        <h2>Make a PDF of {plural(ids.length, "screenshot")}</h2>
        <p>One picture on each page, in the order they are shown. Your screenshots stay as they are.</p>
        <fieldset disabled={busy}>
          <legend>Page size</legend>
          {SIZES.map(([value, name, hint]) => (
            <label key={value} className="check choice">
              <input type="radio" name="page" checked={page === value} onChange={() => setPage(value)} />
              <span>
                {name}
                <small>{hint}</small>
              </span>
            </label>
          ))}
        </fieldset>
        <footer>
          <button type="button" disabled={busy} onClick={onClose}>
            Cancel
          </button>
          <button className="primary" disabled={busy} autoFocus>
            <Icon name="file" size={16} />
            {busy ? "Making the PDF…" : "Save PDF…"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
