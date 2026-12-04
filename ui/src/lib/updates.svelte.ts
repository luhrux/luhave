// Newer versions of Luhave, mirrored from the backend.
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, UPDATES_EVENT, type UpdatesState } from "./api";

class UpdatesStore {
  state = $state<UpdatesState | null>(null);
  /** The message at the top was closed; Settings still shows the update. */
  hidden = $state<string | null>(null);
  pageError = $state<string | null>(null);
  #started = false;

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<UpdatesState>(UPDATES_EVENT, (e) => (this.state = e.payload));
    try {
      this.state = await api.updatesState();
    } catch {
      /* updated by the next event */
    }
  }

  openPage = async () => {
    this.pageError = null;
    try {
      await api.openUpdatePage();
    } catch (e) {
      this.pageError = errorMessage(e);
    }
  };
}

export const updates = new UpdatesStore();
