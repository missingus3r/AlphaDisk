import { Show } from "solid-js";
import { currentToast, dismissToast } from "./toast";

/** The message of `toast()`, above the shortcut bar: a dot (green done, red not done), the text and its action. */
export function ToastHost() {
  return (
    <Show when={currentToast()}>
      {(m) => (
        <div class="toast" classList={{ error: m().kind === "error" }} role="status" aria-live="polite">
          <span class="toast-dot" />
          <span class="toast-text">{m().text}</span>
          <Show when={m().action}>
            {(a) => (
              <button
                class="text-btn toast-action"
                tabIndex={-1}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  a().run();
                  dismissToast();
                }}
              >
                {a().label}
              </button>
            )}
          </Show>
        </div>
      )}
    </Show>
  );
}
