import { useEffect, useId, useRef, useState, type ReactNode, type RefObject } from "react";
import { useFlow, type Toast } from "../../app/store";
import { Check, Warning } from "./icons";

const FOCUSABLE = "button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [href], [tabindex]:not([tabindex=\"-1\"])";

function restoreFallbackFocus() {
  const target =
    document.querySelector<HTMLElement>("main button:not(:disabled), main [href], main [tabindex]:not([tabindex=\"-1\"])") ??
    document.querySelector<HTMLElement>(".nav button[aria-current=\"page\"]:not(:disabled)") ??
    document.querySelector<HTMLElement>(FOCUSABLE);
  target?.focus();
}

/** Tab, Shift+Tab and Escape stay inside an open dialog; focus returns to its trigger on close (07 §6, Task 13). */
function useFocusTrap(ref: RefObject<HTMLElement | null>, onClose?: () => void) {
  // Capture the opener synchronously during first render, BEFORE React commits `<button autoFocus>` inside the modal.
  const [opener] = useState<HTMLElement | null>(() => (typeof document !== "undefined" && document.activeElement instanceof HTMLElement ? document.activeElement : null));
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const box = ref.current;
    if (box && !box.contains(document.activeElement)) {
      const items = [...box.querySelectorAll<HTMLElement>(FOCUSABLE)];
      (items[0] ?? box).focus();
    }
    const onKey = (event: KeyboardEvent) => {
      const current = ref.current;
      if (!current) return;
      if (event.key === "Escape" && onCloseRef.current) {
        event.preventDefault();
        event.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = [...current.querySelectorAll<HTMLElement>(FOCUSABLE)];
      if (items.length === 0) {
        event.preventDefault();
        current.focus();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const inside = current.contains(document.activeElement);
      if (event.shiftKey && (!inside || document.activeElement === first || document.activeElement === current)) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && (!inside || document.activeElement === last)) {
        event.preventDefault();
        first?.focus();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      queueMicrotask(() => {
        // Ignore React StrictMode dev double-mount where the dialog is still connected.
        if (box?.isConnected) return;
        if (opener && opener.isConnected && !opener.hasAttribute("disabled")) {
          opener.focus();
        } else {
          restoreFallbackFocus();
        }
      });
    };
  }, [ref, opener]);
}

/** A centred glass dialog over a blurred scrim. Only dialogs without a running task close on the scrim. */
export function Modal({
  title,
  children,
  wide,
  alert,
  onClose,
}: {
  title: string;
  children: ReactNode;
  wide?: boolean;
  alert?: boolean;
  onClose?: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  useFocusTrap(box, onClose);
  return (
    <>
      <div className="scrim" aria-hidden="true" onClick={onClose} />
      <div ref={box} tabIndex={-1} className={`dialog glass solid${wide ? " wide" : ""}`} role={alert ? "alertdialog" : "dialog"} aria-modal="true" aria-labelledby={titleId}>
        <h2 id={titleId}>{title}</h2>
        {children}
      </div>
    </>
  );
}

function ToastItem({ id, text, action, failed }: Toast) {
  const dismiss = useFlow((s) => s.dismissToast);
  useEffect(() => {
    const timer = window.setTimeout(() => dismiss(id), action ? 6000 : 4000);
    return () => window.clearTimeout(timer);
  }, [id, action, dismiss]);
  return (
    <div className={failed ? "toast glass solid failed" : "toast glass solid"} role="status">
      {failed ? <Warning /> : <Check />}
      <span>{text}</span>
      {action && (
        <button
          onClick={() => {
            dismiss(id);
            action.run();
          }}
        >
          {action.label}
        </button>
      )}
    </div>
  );
}

/** At most two, bottom centre (07 §6). Hidden while measuring, so the screen stays still. */
export function Toasts() {
  const toasts = useFlow((s) => s.toasts);
  const screen = useFlow((s) => s.screen.name);
  if (screen === "measuring" || screen === "after" || toasts.length === 0) return null;
  return (
    <div className="toasts">
      {toasts.map((t) => (
        <ToastItem key={t.id} {...t} />
      ))}
    </div>
  );
}
