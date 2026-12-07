import { listen } from "@tauri-apps/api/event";
import { LIBRARY_CHANGED_EVENT, SHARE_EVENT, THUMBNAIL_READY_EVENT, type ShareProgress } from "./api";

/** Subscribe to a backend event; returns an unsubscribe function (for onMount cleanup). */
function on<T>(event: string, cb: (payload: T) => void): () => void {
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  void listen<T>(event, (e) => cb(e.payload)).then((u) => {
    if (cancelled) u();
    else unlisten = u;
  });
  return () => {
    cancelled = true;
    unlisten?.();
  };
}

export const onLibraryChanged = (cb: () => void) => on<null>(LIBRARY_CHANGED_EVENT, cb);

export const onThumbnailReady = (cb: (t: { id: number; path: string }) => void) =>
  on<{ id: number; path: string }>(THUMBNAIL_READY_EVENT, cb);

export const onShareProgress = (cb: (p: ShareProgress) => void) => on<ShareProgress>(SHARE_EVENT, cb);
