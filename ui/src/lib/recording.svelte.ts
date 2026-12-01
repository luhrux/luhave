// Recording state mirrored from the backend (`recording-state` events) plus a ticking
// clock for the elapsed-time display.
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, RECORDING_STATE_EVENT, type RecordingState } from "./api";

class Recording {
  state = $state<RecordingState | null>(null);
  busy = $state(false);
  now = $state(Date.now());
  #timer: ReturnType<typeof setInterval> | undefined;
  #started = false;

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<RecordingState>(RECORDING_STATE_EVENT, (e) => this.#set(e.payload));
    try {
      this.#set(await api.recordingState());
    } catch {
      /* shown when the user acts */
    }
  }

  #set(s: RecordingState) {
    this.state = s;
    clearInterval(this.#timer);
    if (s.active) this.#timer = setInterval(() => (this.now = Date.now()), 500);
  }

  get elapsedMs(): number {
    const st = this.state?.started_at_ms;
    return this.state?.active && st ? Math.max(0, this.now - st) : 0;
  }

  async toggle() {
    if (this.busy) return;
    this.busy = true;
    try {
      this.#set(this.state?.active ? await api.stopRecording() : await api.startRecording());
    } catch (e) {
      // The backend also emits the state (with `error`) on failure; make sure it shows.
      if (this.state) this.state = { ...this.state, error: errorMessage(e) };
    } finally {
      this.busy = false;
    }
  }
}

export const recording = new Recording();
