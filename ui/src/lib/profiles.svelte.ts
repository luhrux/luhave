// Recording-profile editing. A profile is edited as a draft and only written to the
// settings on Save: saving on every keystroke would restart the replay buffer each time.
// The draft lives here (not in the page) so switching pages does not lose it.
import { api, errorMessage, type ProfileCheck, type ProfileHints, type QualityPreset, type RateControl, type RecordingProfile } from "./api";
import { app } from "./state.svelte";

const CHECK_DELAY_MS = 500;

export function sameJson(a: unknown, b: unknown): boolean {
  // Key order and null/undefined differ between Rust and the editor; compare normalised.
  const norm = (v: unknown): unknown =>
    v && typeof v === "object" && !Array.isArray(v)
      ? Object.fromEntries(
          Object.entries(v)
            .filter(([, x]) => x != null)
            .sort(([x], [y]) => (x < y ? -1 : 1))
            .map(([k, x]) => [k, norm(x)]),
        )
      : v;
  return JSON.stringify(norm(a)) === JSON.stringify(norm(b));
}

class ProfileEditor {
  draft = $state<RecordingProfile | null>(null);
  /** The saved profile the draft started from; null for a new one. */
  original = $state.raw<RecordingProfile | null>(null);
  hints = $state.raw<ProfileHints | null>(null);
  hintsError = $state<string | null>(null);
  check = $state.raw<ProfileCheck | null>(null);
  checking = $state(false);
  saving = $state(false);
  /** Result of the last list action (import, export, delete, save). */
  message = $state<{ text: string; error: boolean } | null>(null);

  dirty = $derived(this.draft != null && (this.original == null || !sameJson(this.draft, this.original)));

  #timer: ReturnType<typeof setTimeout> | undefined;
  #seq = 0;
  #hintSeq = 0;
  /** Preset waiting for recalculated values, and the rate control it last set. */
  #following: { preset: QualityPreset; rc: RateControl } | null = null;

  #open(draft: RecordingProfile, original: RecordingProfile | null) {
    this.draft = draft;
    this.original = original;
    this.hints = null;
    this.#following = null;
    this.hintsError = null;
    this.check = null;
    this.message = null;
    void this.changed();
  }

  edit(p: RecordingProfile) {
    const copy = $state.snapshot(p) as RecordingProfile;
    this.#open(copy, $state.snapshot(p) as RecordingProfile);
  }

  /** Start a new profile from an existing one. */
  copyOf(p: RecordingProfile, name: string) {
    const copy = $state.snapshot(p) as RecordingProfile;
    this.#open({ ...copy, id: this.#newId(), name: this.#uniqueName(name) }, null);
  }

  close() {
    clearTimeout(this.#timer);
    this.#seq++;
    this.#hintSeq++;
    this.draft = null;
    this.original = null;
    this.check = null;
    this.checking = false;
  }

  #newId(): string {
    return `profile-${crypto.randomUUID()}`;
  }

  #uniqueName(name: string): string {
    const taken = new Set(app.settings?.profiles.map((p) => p.name));
    if (!taken.has(name)) return name;
    let n = 2;
    while (taken.has(`${name} (${n})`)) n++;
    return `${name} (${n})`;
  }

  /** Quality preset the draft's rate control currently equals, if any. */
  get activePreset() {
    const rc = this.draft?.video.rate_control;
    return this.hints?.presets.find((p) => sameJson(p.rate_control, rc))?.preset ?? null;
  }

  /**
   * Call after changing the draft. `keep` is a quality preset to stay on: its bitrate is
   * recalculated for the new size, frame rate or codec.
   */
  async changed(keep: QualityPreset | null = null) {
    if (!this.draft) return;
    const before = $state.snapshot(this.draft.video.rate_control) as RateControl;
    // Quick successive changes (typing "1440") must not lose the preset before the first
    // recalculation arrives; a rate control edited by the user ends it.
    if (!keep && this.#following && sameJson(this.#following.rc, before)) keep = this.#following.preset;
    this.#following = keep ? { preset: keep, rc: before } : null;
    clearTimeout(this.#timer);
    const seq = ++this.#seq;
    this.checking = true;
    this.#timer = setTimeout(() => void this.#runCheck(seq), CHECK_DELAY_MS);

    const hintSeq = ++this.#hintSeq;
    try {
      const hints = await api.profileHints($state.snapshot(this.draft.video) as RecordingProfile["video"]);
      if (hintSeq !== this.#hintSeq || !this.draft) return;
      this.hints = hints;
      this.hintsError = null;
      this.#following = null;
      const rc = keep && hints.presets.find((p) => p.preset === keep)?.rate_control;
      // Unless the user changed the rate control while this was loading.
      if (rc && sameJson(this.draft.video.rate_control, before)) this.draft.video.rate_control = { ...rc };
    } catch (e) {
      if (hintSeq === this.#hintSeq) this.hintsError = errorMessage(e);
    }
  }

  async #runCheck(seq: number) {
    if (!this.draft) return;
    try {
      const result = await api.checkProfile($state.snapshot(this.draft) as RecordingProfile);
      if (seq !== this.#seq) return; // edited meanwhile; a newer check is coming
      this.check = result;
      if (result.state === "waiting") {
        this.#timer = setTimeout(() => void this.#runCheck(seq), 1000);
        return;
      }
    } catch (e) {
      if (seq !== this.#seq) return;
      this.check = { state: "failed", backend: null, reason: errorMessage(e) };
    }
    this.checking = false;
  }

  issueFor(field: string): string | undefined {
    if (this.check?.state !== "invalid") return undefined;
    return this.check.issues.find((i) => i.field === field || i.field.startsWith(field + "."))?.message;
  }

  /** Replace the profile list and save it; on failure the old list is restored. */
  async #store(change: (list: RecordingProfile[]) => RecordingProfile[]): Promise<string | null> {
    const s = app.settings;
    if (!s) return "Settings are not loaded.";
    const before = $state.snapshot(s.profiles) as RecordingProfile[];
    s.profiles = change(before);
    if (await app.saveNow()) return null;
    const issue = app.issues[0]?.message;
    const why = issue ?? app.saveError ?? "Saving failed.";
    s.profiles = before;
    await app.saveNow();
    return why;
  }

  async save() {
    if (!this.draft || this.saving) return;
    this.saving = true;
    const p = $state.snapshot(this.draft) as RecordingProfile;
    p.name = p.name.trim();
    const error = await this.#store((list) =>
      list.some((x) => x.id === p.id) ? list.map((x) => (x.id === p.id ? p : x)) : [...list, p],
    );
    this.saving = false;
    if (error) {
      this.message = { text: `Not saved: ${error}`, error: true };
    } else {
      this.close();
      this.message = { text: `Saved “${p.name}”.`, error: false };
    }
  }

  async remove(p: RecordingProfile) {
    const { id, name } = p;
    const error = await this.#store((list) => list.filter((x) => x.id !== id));
    this.message = error ? { text: `Not deleted: ${error}`, error: true } : { text: `Deleted “${name}”.`, error: false };
  }

  async export(p: RecordingProfile) {
    this.message = null;
    try {
      const path = await api.exportProfile($state.snapshot(p) as RecordingProfile);
      if (path) this.message = { text: `Exported to ${path}`, error: false };
    } catch (e) {
      this.message = { text: errorMessage(e), error: true };
    }
  }

  /** Opens the imported profile in the editor, where it is tested before it is saved. */
  async import() {
    this.message = null;
    try {
      const p = await api.importProfile();
      if (p) this.copyOf(p, p.name);
    } catch (e) {
      this.message = { text: errorMessage(e), error: true };
    }
  }
}

export const editor = new ProfileEditor();
