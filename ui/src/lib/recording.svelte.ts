// Recording state mirrored from the backend (`recording-state` events) plus a ticking
// clock for the elapsed-time display.
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, RECORDING_STATE_EVENT, type RecordingState } from "./api";

class Recording {
  state = $state<RecordingState | null>(null);
  busy = $state(false);
  now = $state(Date.now());
  /** When `state` was received; its `recorded_ms` counts on from there. */
  #since = 0;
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
    this.now = this.#since = Date.now();
    clearInterval(this.#timer);
    if (s.active && !s.paused) this.#timer = setInterval(() => (this.now = Date.now()), 500);
  }

  get elapsedMs(): number {
    const s = this.state;
    if (!s?.active) return 0;
    return s.recorded_ms + (s.paused ? 0 : Math.max(0, this.now - this.#since));
  }

  toggle() {
    return this.#run(() => (this.state?.active ? api.stopRecording() : api.startRecording()));
  }

  togglePause() {
    return this.#run(() => api.pauseRecording(!this.state?.paused));
  }

  async #run(action: () => Promise<RecordingState>) {
    if (this.busy) return;
    this.busy = true;
    try {
      this.#set(await action());
    } catch (e) {
      // The backend also emits the state (with `error`) on failure; make sure it shows.
      if (this.state) this.state = { ...this.state, error: errorMessage(e) };
    } finally {
      this.busy = false;
    }
  }
}

export const recording = new Recording();
