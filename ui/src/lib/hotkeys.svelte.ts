// Registration status of every global shortcut, mirrored from the backend.
import { listen } from "@tauri-apps/api/event";
import { api, HOTKEYS_STATE_EVENT, type HotkeyStatus, type HotkeysState } from "./api";

class HotkeysStore {
  state = $state<HotkeysState>({ manager: "luhave", desktop_settings: false, command: "", labels: {}, list: [] });
  #started = false;

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<HotkeysState>(HOTKEYS_STATE_EVENT, (e) => (this.state = e.payload));
    try {
      this.state = await api.hotkeysState();
    } catch {
      /* updated by the next event */
    }
  }

  /** The keys of a shortcut as they are printed on this keyboard. */
  keys(binding: string): string[] {
    return binding.split("+").map((k) => this.state.labels[k] ?? k);
  }

  text(binding: string | null | undefined): string | null {
    return binding ? this.keys(binding).join("+") : null;
  }

  of(action: string): HotkeyStatus | undefined {
    return this.state.list.find((h) => h.action === action);
  }
}

export const hotkeys = new HotkeysStore();
