import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { dismissToast, overlayStore, type OpenDialog } from "../overlays";
import { Icon } from "./Icon";

export function Overlays() {
  const { toasts, dialog } = useSyncExternalStore(overlayStore.subscribe, overlayStore.get);
  return (
    <>
      <div className="toasts" role="status" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className={t.bad ? "toast bad" : "toast"}>
            <Icon name={t.bad ? "warning" : "check"} />
            <div>
              {t.text}
              {t.detail && <small>{t.detail}</small>}
            </div>
            <button className="icon" onClick={() => dismissToast(t.id)} aria-label="Dismiss">
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}
      </div>
      {dialog && <Dialog key={dialog.title} {...dialog} />}
    </>
  );
}

function Dialog({ title, body, confirm = "OK", cancel = "Cancel", danger, input, password, checkbox, info, list, close }: OpenDialog) {
  const ref = useRef<HTMLDialogElement>(null);
  const [text, setText] = useState(input ?? "");
  const [checked, setChecked] = useState(checkbox?.checked ?? false);
  useEffect(() => {
    ref.current?.showModal();
    ref.current?.querySelector("input")?.select();
  }, []);
  const blocked = input !== undefined && !text.trim();
  return (
    <dialog
      ref={ref}
      onCancel={(e) => {
        e.preventDefault();
        close(null);
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!blocked) close({ text: text.trim(), checked });
        }}
      >
        <h2>{title}</h2>
        {body && <p>{body}</p>}
        {list && (
          <ul className="selectable">
            {list.map(([name, reason], i) => (
              <li key={i}>
                <b>{name}</b> {reason}
              </li>
            ))}
          </ul>
        )}
        {input !== undefined && (
          <input
            type={password ? "password" : "text"}
            value={text}
            maxLength={150}
            onChange={(e) => setText(e.target.value)}
            aria-label={title}
            autoFocus
          />
        )}
        {checkbox && (
          <label className="check">
            <input type="checkbox" checked={checked} onChange={(e) => setChecked(e.target.checked)} />
            <span>
              {checkbox.label}
              {checkbox.hint && <small>{checkbox.hint}</small>}
            </span>
          </label>
        )}
        <footer>
          {!info && (
            <button type="button" onClick={() => close(null)}>
              {cancel}
            </button>
          )}
          <button className={danger ? "danger" : "primary"} disabled={blocked} autoFocus={input === undefined}>
            {info ? "Close" : confirm}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
