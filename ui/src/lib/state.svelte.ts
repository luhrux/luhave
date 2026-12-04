// Global UI state. Settings are edited in place (Svelte 5 deep reactivity) and
// auto-saved after a short debounce; the backend validates and persists them.
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, isCommandError, NOTICES_EVENT, type Bootstrap, type Settings, type ValidationIssue } from "./api";
import { encoders } from "./encoders.svelte";
import { recording } from "./recording.svelte";
import { replay } from "./replay.svelte";
import { hotkeys } from "./hotkeys.svelte";
import { games } from "./games.svelte";
import { audio } from "./audio.svelte";
import { updates } from "./updates.svelte";

export type Page = "home" | "clips" | "screenshots" | "recording" | "games" | "settings";

class AppState {
  boot = $state<Bootstrap | null>(null);
  settings = $state<Settings | null>(null);
  /** The desktop, not Luhave, decides there what may be recorded. */
  linux = $derived(this.boot?.os.startsWith("linux") ?? false);
  loadError = $state<string | null>(null);
  page = $state<Page>("home");
  /** The setup was opened again from the settings. */
  setupOpen = $state(false);
  /** Clip shown in the player on the Clips page (null = grid). */
  openClipId = $state<number | null>(null);

  /** Background notices from the backend (e.g. recovered recordings). */
  notices = $state<string[]>([]);

  async dismissNotices() {
    this.notices = [];
    try {
      await api.dismissNotices();
    } catch {
      /* the next notices event will resync */
    }
  }

  issues = $state<ValidationIssue[]>([]);
  saveStatus = $state<"idle" | "saving" | "saved" | "error">("idle");
  saveError = $state<string | null>(null);

  #timer: ReturnType<typeof setTimeout> | undefined;
  #pending = false;

  async init() {
    try {
      const boot = await api.bootstrap();
      this.boot = boot;
      this.settings = boot.settings;
      void encoders.start();
      void recording.start();
      void replay.start();
      void games.start();
      void hotkeys.start();
      void audio.start();
      void updates.start();
      void listen<string[]>(NOTICES_EVENT, (e) => (this.notices = e.payload));
      this.notices = await api.notices();
    } catch (e) {
      this.loadError = errorMessage(e);
    }
  }

  /** Call after mutating `settings`. Saves after 300 ms of inactivity. */
  scheduleSave() {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => void this.#save(), 300);
  }

  /** Save immediately. False if it failed; see `issues` and `saveError`. */
  async saveNow(): Promise<boolean> {
    clearTimeout(this.#timer);
    // Let a save that is already running (with older values) finish first.
    while (this.saveStatus === "saving") await new Promise((r) => setTimeout(r, 20));
    await this.#save();
    return this.saveStatus === "saved";
  }

  async #save() {
    if (!this.settings) return;
    if (this.saveStatus === "saving") {
      this.#pending = true;
      return;
    }
    this.saveStatus = "saving";
    try {
      await api.saveSettings($state.snapshot(this.settings) as Settings);
      void encoders.refresh(); // profile/encoder choices may have changed
      this.issues = [];
      this.saveError = null;
      this.saveStatus = "saved";
    } catch (e) {
      this.issues = isCommandError(e) ? e.issues : [];
      this.saveError = errorMessage(e);
      this.saveStatus = "error";
    }
    if (this.#pending) {
      this.#pending = false;
      void this.#save();
    }
  }

  /** Validation message for a dotted field path (exact match or child path). */
  issueFor(field: string): string | undefined {
    return this.issues.find((i) => i.field === field || i.field.startsWith(field + "."))?.message;
  }
}

export const app = new AppState();
