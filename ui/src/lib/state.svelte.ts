// Global UI state. Settings are edited in place (Svelte 5 deep reactivity) and
// auto-saved after a short debounce; the backend validates and persists them.
import { api, errorMessage, isCommandError, type Bootstrap, type Settings, type ValidationIssue } from "./api";
import { encoders } from "./encoders.svelte";
import { recording } from "./recording.svelte";

export type Page = "home" | "clips" | "screenshots" | "recording" | "games" | "settings";

class AppState {
  boot = $state<Bootstrap | null>(null);
  settings = $state<Settings | null>(null);
  loadError = $state<string | null>(null);
  page = $state<Page>("home");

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
    } catch (e) {
      this.loadError = errorMessage(e);
    }
  }

  /** Call after mutating `settings`. Saves after 300 ms of inactivity. */
  scheduleSave() {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => void this.#save(), 300);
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
