// Audio capture status and microphone mute, mirrored from the backend.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

export interface AudioSourceStatus {
  source: "system" | "microphone" | "game";
  state: "starting" | "running" | "waiting" | "error" | "stopped";
  error: string | null;
}

export interface AudioUiState {
  mic_muted: boolean;
  sources: AudioSourceStatus[];
}

export interface AudioDevice {
  id: string;
  name: string;
  default: boolean;
}

class AudioStore {
  devices = $state<{ outputs: AudioDevice[]; inputs: AudioDevice[] }>({ outputs: [], inputs: [] });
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

  async refreshDevices() {
    try {
      this.devices = await invoke("audio_devices");
    } catch {
      /* the default device still works */
    }
  }

  async setMuted(muted: boolean) {
    this.state = await invoke<AudioUiState>("set_mic_muted", { muted });
  }

  of(source: AudioSourceStatus["source"]): AudioSourceStatus | undefined {
    return this.state.sources.find((s) => s.source === source);
  }
}

export const audio = new AudioStore();
