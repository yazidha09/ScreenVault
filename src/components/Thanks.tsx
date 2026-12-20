import { useEffect, useState } from "react";
import { api, EVERYTHING, type ProjectPage, type Settings } from "../api";
import { attempt } from "../overlays";
import type { SettingsHook } from "../useSettings";
import { Icon } from "./Icon";

const DAY = 86_400_000;
/** Someone must have had time to form an opinion before being asked for one. */
const FIRST_AFTER = 3 * DAY;
const AGAIN_AFTER = 14 * DAY;
const MOST_TIMES = 2;
const ENOUGH_SCREENSHOTS = 10;

/** Whether it is time to ask for a star and feedback, leaving aside how much there is in the library. */
function isDue(s: Settings, now: number): boolean {
  if (!s.tourDone || s.starAsked >= MOST_TIMES) return false;
  return now >= (s.starNext || s.usedSince + FIRST_AFTER);
}

/**
 * Asks for a star and for feedback, in the corner and without blocking anything: after three days of use
 * and ten screenshots, at most twice, and never again after an answer.
 */
export function Thanks({ hook, quiet }: { hook: SettingsHook; quiet: boolean }) {
  const [open, setOpen] = useState(false);
  const s = hook.view?.settings;
  const { save } = hook;
  useEffect(() => {
    if (!s || open || quiet) return;
    if (!s.usedSince) return void save({ usedSince: Date.now() });
    // A moment after the window has opened, not in the middle of whatever it was opened for.
    const t = setTimeout(async () => {
      if (isDue(s, Date.now()) && (await api.count(EVERYTHING)) >= ENOUGH_SCREENSHOTS) setOpen(true);
    }, 4_000);
    return () => clearTimeout(t);
  }, [s, open, quiet, save]);
  if (!open || quiet || !s) return null;

  const later = () => {
    setOpen(false);
    void save({ starAsked: s.starAsked + 1, starNext: Date.now() + AGAIN_AFTER });
  };
  const go = (page: ProjectPage) => {
    setOpen(false);
    void attempt(api.openProject(page));
    void save({ starAsked: MOST_TIMES });
  };
  return (
    <div className="thanks" role="dialog" aria-label="Do you like ScreenVault?">
      <button className="icon" onClick={later} aria-label="Close" title="Close">
        <Icon name="close" size={15} />
      </button>
      <h2>
        <Icon name="star" size={20} filled />
        Do you like ScreenVault?
      </h2>
      <p>
        It is free and made by one person. I would really appreciate a star on GitHub, and your feedback if something does not
        work.
      </p>
      <div className="buttons start">
        <button className="primary" onClick={() => go("repo")}>
          Give a star
        </button>
        <button onClick={() => go("bug")}>Report a problem</button>
        <button className="quiet" onClick={later}>
          Later
        </button>
      </div>
    </div>
  );
}
