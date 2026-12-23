import { createRoot } from "react-dom/client";
import { Overlays } from "./components/Overlays";
import { translatePage } from "./i18n";
import { applyLook, cachedSettings } from "./useSettings";
import "./styles.css";

applyLook(cachedSettings());

// This is an app, not a page: no browser menu except where text can be edited.
document.addEventListener("contextmenu", (e) => {
  if (!(e.target as HTMLElement).closest("input, textarea, .selectable")) e.preventDefault();
});

// Each window loads only its own part.
const pages = {
  "#quick": async () => (await import("./QuickFind")).QuickFind,
  "#paste": async () => (await import("./PastePicker")).PastePicker,
  "#editor": async () => (await import("./editor/Editor")).EditorWindow,
  "": async () => (await import("./App")).App,
};
const Page = await pages[location.hash as keyof typeof pages]();

translatePage();
createRoot(document.getElementById("root")!).render(
  <>
    <Page />
    {location.hash !== "#quick" && location.hash !== "#paste" && <Overlays />}
  </>,
);
