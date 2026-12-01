// Encoder probe state: fetched on demand and refreshed when the backend announces the
// probe finished, or when settings (profiles) change.
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, ENCODERS_READY_EVENT, BACKEND_NAMES, CODEC_NAMES, type EncoderStatus, type ProfileEncoder } from "./api";

class EncoderState {
  status = $state<EncoderStatus | null>(null);
  error = $state<string | null>(null);
  #listening = false;

  async refresh() {
    try {
      this.status = await api.encoderStatus();
      this.error = null;
    } catch (e) {
      this.error = errorMessage(e);
    }
  }

  async start() {
    if (!this.#listening) {
      this.#listening = true;
      await listen(ENCODERS_READY_EVENT, () => void this.refresh());
    }
    await this.refresh();
  }
}

export const encoders = new EncoderState();

/** One-line description of what a profile's encoder resolved to. */
export function describe(p: ProfileEncoder | null | undefined, probing: boolean): { text: string; ok: boolean } {
  if (!p) return { text: probing ? "Detecting encoders…" : "—", ok: false };
  const r = p.resolved;
  if (r.kind === "ok") {
    return { text: `${BACKEND_NAMES[r.backend]} · ${CODEC_NAMES[p.codec]}${r.auto ? " (auto)" : ""}`, ok: true };
  }
  return { text: `Unavailable: ${r.reason}`, ok: false };
}
