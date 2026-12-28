import { useEffect, useRef } from "react";
import { Layer } from "./Layer";
import { useLeave } from "./motion";
import { useToastStore, type ToastMessage } from "./toastStore";
import "./ui.css";

const TOAST_MS = 3_000;

/** 토스트를 그리는 곳. 앱에 하나만 둔다. */
export function ToastHost() {
  const message = useToastStore((state) => state.message);
  const clear = useToastStore((state) => state.clear);

  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(clear, message.action?.ms ?? TOAST_MS);
    return () => window.clearTimeout(timer);
  }, [message, clear]);

  return (
    <Layer>
      <div className="m-toast-host" role="status" aria-live="polite">
        {message && (
          <Toast key={message.id} message={message} onClose={clear} />
        )}
      </div>
    </Layer>
  );
}

function Toast({
  message,
  onClose,
}: {
  message: ToastMessage;
  onClose: () => void;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  useLeave(ref, "toast");
  return (
    <button
      type="button"
      ref={ref}
      className="m-toast"
      data-tone={message.tone}
      onClick={() => {
        message.action?.run();
        onClose();
      }}
    >
      {message.text}
      {message.action && (
        <span className="m-toast-action">{message.action.label}</span>
      )}
    </button>
  );
}
