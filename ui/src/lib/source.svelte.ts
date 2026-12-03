// What gets recorded: the choices the system offers and names for the current one.
import { api, errorMessage, type CaptureSource, type SourceChoices } from "./api";
import { app } from "./state.svelte";

export function sourceLabel(s: CaptureSource | undefined): string {
  if (app.linux) return "The shared screen or window";
  switch (s?.kind) {
    case "display":
      return s.name;
    case "game":
      return "The game's window";
    case "window":
      return s.title || s.executable;
    default:
      return "Main screen";
  }
}

const key = (s: CaptureSource) => (s.kind === "display" ? `display ${s.id}` : s.kind === "window" ? `window ${s.executable} ${s.title}` : s.kind);

export interface SourceOption {
  key: string;
  label: string;
  source: CaptureSource;
}

class Sources {
  choices = $state<SourceChoices>({ displays: [], windows: [] });
  error = $state<string | null>(null);
  asking = $state(false);

  displays = $derived.by((): SourceOption[] =>
    this.choices.displays.map((d) => {
      const name = `${d.name} (${d.width}×${d.height}${d.primary ? ", main now" : ""})`;
      const source: CaptureSource = { kind: "display", id: d.id, name: d.name };
      return { key: key(source), label: name, source };
    }),
  );
  windows = $derived.by((): SourceOption[] =>
    this.choices.windows.map((w) => {
      const source: CaptureSource = { kind: "window", ...w };
      return { key: key(source), label: `${w.title} (${w.executable})`, source };
    }),
  );

  current = $derived(app.settings ? key(app.settings.capture.source) : "");
  /** The chosen display or window, if it is not in the lists right now. */
  missing = $derived.by((): string | null => {
    const s = app.settings?.capture.source;
    if (!s || (s.kind !== "display" && s.kind !== "window")) return null;
    if ([...this.displays, ...this.windows].some((o) => o.key === this.current)) return null;
    return sourceLabel(s);
  });

  async refresh() {
    try {
      this.choices = await api.captureSources();
      this.error = null;
    } catch (e) {
      this.error = errorMessage(e);
    }
  }

  /** Linux: waits until the user has chosen in the desktop's window. */
  async ask() {
    this.asking = true;
    this.error = null;
    try {
      await api.chooseSource();
    } catch (e) {
      this.error = errorMessage(e);
    } finally {
      this.asking = false;
    }
  }

  choose(k: string) {
    if (!app.settings) return;
    const fixed: CaptureSource[] = [{ kind: "main_display" }, { kind: "game" }];
    const s = [...fixed, ...[...this.displays, ...this.windows].map((o) => o.source)].find((x) => key(x) === k);
    if (!s) return;
    app.settings.capture.source = s;
    app.scheduleSave();
  }
}

export const sources = new Sources();
