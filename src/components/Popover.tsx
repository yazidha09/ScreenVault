import { type ReactNode, useEffect, useRef, useState } from "react";

/** A button that opens a small panel next to it. Closes on outside click, Escape, or `close()`. */
export function Popover({
  button,
  className = "",
  label,
  align = "end",
  up = false,
  children,
}: {
  button: ReactNode;
  className?: string;
  label: string;
  align?: "start" | "end";
  /** Opens above the button, for buttons near the bottom of the window. */
  up?: boolean;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      setOpen(false);
      ref.current?.querySelector("button")?.focus();
    };
    addEventListener("pointerdown", outside, true);
    addEventListener("keydown", escape, true);
    return () => {
      removeEventListener("pointerdown", outside, true);
      removeEventListener("keydown", escape, true);
    };
  }, [open]);
  return (
    <div className="popover" ref={ref}>
      <button
        className={className}
        aria-label={label}
        title={label}
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          setOpen(!open);
        }}
      >
        {button}
      </button>
      {open && <div className={`panel ${align}${up ? " up" : ""}`}>{children(() => setOpen(false))}</div>}
    </div>
  );
}
