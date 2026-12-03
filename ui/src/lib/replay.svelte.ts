// Instant-replay state from the backend (`replay-state` events) plus a 1 s refresh while
// the buffer is running, so its fill level stays current.
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, REPLAY_STATE_EVENT, type ReplayUiState } from "./api";

class Replay {
  state = $state<ReplayUiState | null>(null);
  saving = $state(false);
  saveError = $state<string | null>(null);
  #timer: ReturnType<typeof setInterval> | undefined;
  #started = false;

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<ReplayUiState>(REPLAY_STATE_EVENT, (e) => this.#set(e.payload));
    try {
      this.#set(await api.replayState());
    } catch {
      /* shown on next event */
    }
  }

  #set(s: ReplayUiState) {
    this.state = s;
    const running = !!s.status?.active;
    if (running && !this.#timer) {
      this.#timer = setInterval(async () => {
        try {
          this.state = await api.replayState();
        } catch {
          /* ignore transient errors */
        }
      }, 1000);
    } else if (!running && this.#timer) {
      clearInterval(this.#timer);
      this.#timer = undefined;
    }
  }

  /** Without `seconds`: everything that is kept. */
  async save(seconds?: number) {
    if (this.saving) return;
    this.saving = true;
    this.saveError = null;
    try {
      this.#set(await api.saveReplay(seconds));
    } catch (e) {
      this.saveError = errorMessage(e);
    } finally {
      this.saving = false;
    }
  }
}

export const replay = new Replay();
