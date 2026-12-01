// Audio capture status and microphone mute, mirrored from the backend.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

export interface AudioSourceStatus {
  source: "system" | "microphone";
  state: "starting" | "running" | "error" | "stopped";
  error: string | null;
}

export interface AudioUiState {
  mic_muted: boolean;
  sources: AudioSourceStatus[];
}

class AudioStore {
  state = $state<AudioUiState>({ mic_muted: false, sources: [] });
  #started = false;

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<AudioUiState>("audio-state", (e) => (this.state = e.payload));
    await this.refresh();
    // Device status changes (starting → running, unplugged → error) happen on capture
    // threads without an event; a light 2 s refresh keeps the badges honest.
    setInterval(() => {
      if (this.state.sources.length > 0) void this.refresh();
    }, 2000);
  }

  async refresh() {
    try {
      this.state = await invoke<AudioUiState>("audio_state");
    } catch {
      /* ignore */
    }
  }

  async setMuted(muted: boolean) {
    this.state = await invoke<AudioUiState>("set_mic_muted", { muted });
  }

  of(source: "system" | "microphone"): AudioSourceStatus | undefined {
    return this.state.sources.find((s) => s.source === source);
  }
}

export const audio = new AudioStore();
