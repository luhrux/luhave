import { listen } from "@tauri-apps/api/event";
import { LIBRARY_CHANGED_EVENT } from "./api";

/** Subscribe to library changes; returns an unsubscribe function (for onMount cleanup). */
export function onLibraryChanged(cb: () => void): () => void {
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  void listen(LIBRARY_CHANGED_EVENT, cb).then((u) => {
    if (cancelled) u();
    else unlisten = u;
  });
  return () => {
    cancelled = true;
    unlisten?.();
  };
}
