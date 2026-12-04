<script lang="ts">
  // First-start setup. Everything is edited in a copy; nothing is saved before "Finish".
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, errorMessage, BACKEND_NAMES, type RecordingProfile, type Settings, type SetupCheck, type SetupOption } from "./api";
  import { app } from "./state.svelte";
  import { games } from "./games.svelte";
  import { hotkeys } from "./hotkeys.svelte";
  import { formatBytes, formatSeconds, peakKbps } from "./format";

  const first = !app.settings?.general.first_run_complete;
  let d = $state($state.snapshot(app.settings) as Settings);
  let check = $state<SetupCheck | null>(null);
  /** Index into the options; null keeps the profiles that are chosen now. */
  let quality = $state<number | null>(null);
  let error = $state<string | null>(null);
  let saving = $state(false);
  let gone = false;

  const LENGTHS = [30, 60, 120, 300];
  const ready = $derived(check?.state === "ready" ? check : null);
  const picked = $derived(ready && quality !== null ? ready.options[quality] : undefined);
  const sound = $derived(d.audio.game.enabled ? "game" : d.audio.system.enabled ? "system" : "off");
  const source = $derived(d.capture.source.kind);
  const replayProfile = $derived(picked?.replay ?? d.profiles.find((p) => p.id === d.replay.profile_id));

  /** Memory the replay needs at most, in bytes. */
  const memory = $derived.by(() => {
    const on = [d.audio.game, d.audio.system, d.audio.microphone].filter((x) => x.enabled).length;
    const k = replayProfile && peakKbps(replayProfile, d.audio.separate_tracks && on > 1 ? on + 1 : Math.min(on, 1));
    return k == null ? null : ((k * 1000) / 8) * d.replay.duration_secs;
  });
  const limitMb = $derived(memory == null ? 0 : Math.ceil((memory * 1.1) / 1024 / 1024 / 256) * 256);

  onMount(() => {
    void measure();
    return () => (gone = true);
  });

  async function measure() {
    check = null;
    try {
      let c = await api.setupCheck();
      while (c.state === "waiting" && !gone) {
        await new Promise((r) => setTimeout(r, 500));
        c = await api.setupCheck();
      }
      check = c;
      if (c.state === "ready" && first) {
        const i = c.options.findIndex((o) => o.recommended);
        quality = i < 0 ? null : i;
      }
    } catch (e) {
      check = { state: "failed", reason: errorMessage(e) };
    }
  }

  function speed(o: SetupOption): string {
    if (o.speed_fps === null) return "Does not work here";
    return `${(o.speed_fps / o.fps).toFixed(1)}× as fast as needed`;
  }

  function setSound(v: "system" | "game" | "off") {
    d.audio.system.enabled = v === "system";
    d.audio.game.enabled = v === "game";
  }

  async function pickFolder() {
    try {
      const dir = await open({ directory: true, multiple: false, defaultPath: d.storage.clips_dir ?? undefined });
      if (typeof dir === "string") d.storage.clips_dir = dir;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  /** Id of this profile, added if needed. One the user has changed stays as it is. */
  function use(p: RecordingProfile): string {
    const key = (x: RecordingProfile) => JSON.stringify([x.video, x.audio]);
    let id = p.id;
    for (let n = 2; ; n++) {
      const same = d.profiles.find((x) => x.id === id);
      if (same && key(same) === key(p)) return id;
      if (!same) break;
      id = `${p.id}-${n}`;
    }
    d.profiles.push({ ...p, id, name: id === p.id ? p.name : `${p.name} (setup)` });
    return id;
  }

  async function finish() {
    if (picked) {
      d.replay.profile_id = use(picked.replay);
      d.recording.profile_id = use(picked.recording);
    }
    if (d.replay.enabled && limitMb > d.replay.max_memory_mb) d.replay.max_memory_mb = limitMb;
    await store($state.snapshot(d) as Settings);
  }

  /** The settings stay what they were. */
  async function skip() {
    if (first) await store($state.snapshot(app.settings) as Settings);
    else app.setupOpen = false;
  }

  async function store(next: Settings) {
    saving = true;
    error = null;
    const before = $state.snapshot(app.settings) as Settings;
    next.general.first_run_complete = true;
    try {
      await api.saveSettings(next);
      app.settings = next;
      app.setupOpen = false;
      await app.saveNow(); // refreshes what depends on the settings
    } catch (e) {
      app.settings = before;
      error = errorMessage(e);
    } finally {
      saving = false;
    }
  }
</script>

<div class="page">
  <div class="stack">
    <header>
      <h1>{first ? "Welcome to Luhave" : "Setup"}</h1>
      <p class="muted">
        {first
          ? "A few choices, then you are ready. Nothing is recorded until you finish or skip this. You can change everything later."
          : "Nothing changes until you press Finish."}
      </p>
    </header>

    <section class="card">
      <h2>Picture</h2>
      {#if check === null}
        <p class="muted" role="status">Testing how fast this computer can record. This takes up to half a minute…</p>
      {:else if check.state === "failed"}
        <p class="field-error selectable">The test did not work: {check.reason}</p>
        <div class="row gap"><button class="btn" onclick={measure}>Try again</button><span class="faint">You can also go on; the standard profiles are used then.</span></div>
      {:else if ready}
        <p class="muted">
          Measured with {BACKEND_NAMES[ready.backend]}{ready.backend === "software" ? ", because no graphics card encoder works here" : ""}. A game running at the same time makes it slower, so more is better.
        </p>
        {#if ready.slow}
          <p class="warn-text gap">Nothing here is fast enough to be sure that recording next to a game runs smoothly. The lightest choice is suggested.</p>
        {/if}
        <div class="options" role="radiogroup" aria-label="Picture">
          {#if !first}
            <label class="option" class:active={quality === null}>
              <input type="radio" name="quality" checked={quality === null} onchange={() => (quality = null)} />
              <span class="what">Keep what is chosen now</span>
            </label>
          {/if}
          {#each ready.options as o, i (i)}
            <label class="option" class:active={quality === i} class:off={o.speed_fps === null}>
              <input type="radio" name="quality" checked={quality === i} disabled={o.speed_fps === null} onchange={() => (quality = i)} />
              <span class="what">{o.width}×{o.height}, {o.fps} FPS {#if o.recommended}<span class="badge">Suggested</span>{/if}</span>
              <span class="faint">{speed(o)}</span>
            </label>
          {/each}
        </div>
      {/if}
    </section>

    <section class="card">
      <h2>What to record</h2>
      <div class="setting">
        <div class="label">
          <span>Picture from</span>
          <span class="hint">
            {#if app.linux}The screen or window you choose in a window of your desktop. It opens when Luhave records for the first time.
            {:else if source === "game"}Only the window of the game Luhave detects. Nothing is recorded while no game runs.
            {:else if source === "main_display"}Everything shown on your main screen, also outside games.
            {:else}The screen or window you chose on the Recording page.{/if}
          </span>
        </div>
        {#if !app.linux}<div class="segmented">
          <button class:active={source === "main_display"} onclick={() => (d.capture.source = { kind: "main_display" })}>Main screen</button>
          <button class:active={source === "game"} onclick={() => ((d.capture.source = { kind: "game" }), (d.games.enabled = true))}>Only the game</button>
        </div>{/if}
      </div>
      <div class="setting">
        <div class="label">
          <span>Sound</span>
          <span class="hint">
            {#if sound === "game"}Only the game, without music or voice chat. Needs Windows 10 version 2004 or newer.
            {:else if sound === "system"}Everything the computer plays: game, voice chat, music.
            {:else}Nothing the computer plays.{/if}
          </span>
        </div>
        <div class="segmented">
          <button class:active={sound === "system"} onclick={() => setSound("system")}>Everything</button>
          {#if games.state?.supported || sound === "game"}<button class:active={sound === "game"} onclick={() => (setSound("game"), (d.games.enabled = true))}>Only the game</button>{/if}
          <button class:active={sound === "off"} onclick={() => setSound("off")}>Off</button>
        </div>
      </div>
      <div class="setting">
        <div class="label"><span>My microphone</span><span class="hint">Your voice in the clips. Choose another device on the Recording page.</span></div>
        <input type="checkbox" class="switch" aria-label="My microphone" bind:checked={d.audio.microphone.enabled} />
      </div>
    </section>

    <section class="card">
      <h2>Clips</h2>
      <div class="setting">
        <div class="label">
          <span>Instant replay</span>
          <span class="hint">Always keeps the last moments in memory, so you can save them with {app.linux ? "a button or a shortcut" : (hotkeys.text(d.hotkeys.save_replay) ?? "a shortcut")} after something happened.</span>
        </div>
        <input type="checkbox" class="switch" aria-label="Instant replay" bind:checked={d.replay.enabled} />
      </div>
      {#if d.replay.enabled}
        <div class="setting">
          <div class="label"><span>Keep the last</span>{#if memory != null}<span class="hint">Uses up to {formatBytes(memory)} of memory.</span>{/if}</div>
          <div class="segmented">
            {#each LENGTHS as l (l)}
              <button class:active={d.replay.duration_secs === l} onclick={() => (d.replay.duration_secs = l)}>{formatSeconds(l)}</button>
            {/each}
          </div>
        </div>
      {/if}
      <div class="setting">
        <div class="label"><span>Save clips in</span><span class="hint mono selectable">{d.storage.clips_dir ?? app.boot?.paths.default_clips_dir}</span></div>
        <button class="btn" onclick={pickFolder}>Change…</button>
      </div>
    </section>

    {#if error}<p class="field-error selectable" role="alert">{error}</p>{/if}
    <div class="row end">
      <button class="btn" onclick={skip} disabled={saving}>{first ? "Skip and use the standard settings" : "Cancel"}</button>
      <button class="btn primary" onclick={finish} disabled={saving || check === null}>Finish</button>
    </div>
  </div>
</div>

<style>
  .page {
    height: 100%;
    overflow-y: auto;
    padding: var(--space-6) var(--space-5);
  }
  .stack {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 720px;
    margin: 0 auto;
  }
  header p {
    margin-top: 4px;
  }
  .card h2 {
    margin-bottom: var(--space-2);
  }
  .gap {
    margin-top: var(--space-2);
  }
  .options {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-top: var(--space-3);
  }
  .option {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-s);
    cursor: pointer;
  }
  .option.active {
    border-color: var(--accent);
    background: var(--surface-2);
  }
  .option.off {
    opacity: 0.5;
    cursor: default;
  }
  .option input {
    accent-color: var(--accent);
    margin: 0;
  }
  .what {
    flex: 1;
  }
  .badge {
    margin-left: 6px;
  }
  .warn-text {
    color: var(--warning);
  }
  .hint {
    overflow-wrap: anywhere;
  }
  .end {
    justify-content: flex-end;
  }
</style>
