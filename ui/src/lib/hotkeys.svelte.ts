// Registration status of every global shortcut, mirrored from the backend.
import { listen } from "@tauri-apps/api/event";
import { api, HOTKEYS_STATE_EVENT, type HotkeyStatus } from "./api";

class HotkeysStore {
  list = $state<HotkeyStatus[]>([]);
  #started = false;

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<HotkeyStatus[]>(HOTKEYS_STATE_EVENT, (e) => (this.list = e.payload));
    try {
      this.list = await api.hotkeysState();
    } catch {
      /* updated by the next event */
    }
  }

  of(action: string): HotkeyStatus | undefined {
    return this.list.find((h) => h.action === action);
  }
}

export const hotkeys = new HotkeysStore();
