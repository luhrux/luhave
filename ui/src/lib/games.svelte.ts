// Detected games from the backend (`games-state` events, sent only when something changes).
import { listen } from "@tauri-apps/api/event";
import { api, GAMES_STATE_EVENT, type Game, type GamesState } from "./api";
import { app } from "./state.svelte";
import { encoders } from "./encoders.svelte";

class Games {
  state = $state<GamesState | null>(null);
  #started = false;

  /** One line for "Current game". */
  label = $derived.by(() => {
    if (!this.state) return "Checking…";
    if (!this.state.supported) return "Not available on this system yet";
    if (!app.settings?.games.enabled) return "Detection is off";
    if (this.state.error) return this.state.error;
    return this.state.current?.name ?? "None running";
  });

  async start() {
    if (this.#started) return;
    this.#started = true;
    await listen<GamesState>(GAMES_STATE_EVENT, (e) => {
      this.state = e.payload;
      void encoders.refresh(); // the current game may use other profiles
    });
    try {
      this.state = await api.gamesState();
    } catch {
      /* shown on next event */
    }
  }

  /** Create a rule unless the program already has one. Returns whether it was new. */
  add(g: Pick<Game, "key" | "name">, excluded = false): boolean {
    const rules = app.settings?.games.rules;
    if (!rules || rules.some((r) => r.key === g.key)) return false;
    rules.push({ key: g.key, name: g.name, excluded, replay_profile_id: null, recording_profile_id: null });
    app.scheduleSave();
    return true;
  }
}

export const games = new Games();
