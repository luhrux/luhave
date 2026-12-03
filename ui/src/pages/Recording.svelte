<script lang="ts">
  import type { RecordingProfile, Settings } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { formatBytes, formatSeconds, rcSummary, videoSummary } from "../lib/format";
  import PageHeader from "../lib/PageHeader.svelte";
  import ProfileList from "../lib/ProfileList.svelte";
  import SizeEstimates from "../lib/SizeEstimates.svelte";
  import RecordControl from "../lib/RecordControl.svelte";
  import ReplayControl from "../lib/ReplayControl.svelte";
  import SourcePicker from "../lib/SourcePicker.svelte";
  import AudioSettings from "../lib/AudioSettings.svelte";

  const s = $derived(app.settings as Settings);
  const PRESET_DURATIONS = [30, 60, 120];
  let customDuration = $state(false);

  $effect(() => {
    if (!PRESET_DURATIONS.includes(s.replay.duration_secs)) customDuration = true;
  });

  /** Tracks written: one mixed track, plus one per enabled source when separate tracks are on. */
  const audioTracks = $derived.by(() => {
    const a = s.audio;
    const sources = [a.game, a.system, a.microphone].filter((x) => x.enabled).length;
    if (sources === 0) return 0;
    return a.separate_tracks && sources > 1 ? 1 + sources : 1;
  });

  const replayProfile = $derived(s.profiles.find((p) => p.id === s.replay.profile_id));
  const recordProfile = $derived(s.profiles.find((p) => p.id === s.recording.profile_id));

  /** Worst-case video+audio bitrate (kbps) for the replay buffer memory check. */
  function peakKbps(p: RecordingProfile): number | null {
    const rc = p.video.rate_control;
    const video = rc.mode === "cbr" ? rc.bitrate_kbps : rc.mode === "vbr" ? rc.max_kbps : rc.mode === "cq" ? (rc.max_kbps ?? null) : null;
    return video == null ? null : video + p.audio.bitrate_kbps * audioTracks;
  }

  const replayBytes = $derived.by(() => {
    if (!replayProfile) return null;
    const k = peakKbps(replayProfile);
    return k == null ? null : (k * 1000 / 8) * s.replay.duration_secs;
  });
  const capBytes = $derived(s.replay.max_memory_mb * 1024 * 1024);

  function setDuration(secs: number) {
    customDuration = false;
    s.replay.duration_secs = secs;
    app.scheduleSave();
  }
</script>

<PageHeader title="Recording" subtitle="Instant replay and manual recording" />

<div class="stack">
  <section class="card">
    <h2>Record</h2>
    <RecordControl />
    <SourcePicker />
    <p class="hint faint">
      Uses the recording profile and the audio sources below. A change here restarts the replay
      buffer; a running recording keeps what it started with.
      Recordings are written crash-safe and appear in Clips when you stop. If the recording and
      replay profiles encode identically, both share one encoder.
    </p>
  </section>

  <section class="card">
    <h2>Instant replay</h2>
    <ReplayControl />
    <div class="setting">
      <div class="label"><span>Keep a replay buffer</span><span class="hint">Continuously records in memory so you can save what just happened.</span></div>
      <input type="checkbox" class="switch" bind:checked={s.replay.enabled} onchange={() => app.scheduleSave()} />
    </div>
    <div class="setting">
      <div class="label"><span>Replay length</span><span class="hint">How much is kept, and saved when you press the replay shortcut.</span></div>
      <div class="row">
        <div class="segmented">
          {#each PRESET_DURATIONS as d (d)}
            <button class:active={!customDuration && s.replay.duration_secs === d} onclick={() => setDuration(d)}>{formatSeconds(d)}</button>
          {/each}
          <button class:active={customDuration} onclick={() => (customDuration = true)}>Custom</button>
        </div>
        {#if customDuration}
          <input
            class="input num"
            class:invalid={!!app.issueFor("replay.duration_secs")}
            type="number"
            min="5"
            max="1800"
            bind:value={s.replay.duration_secs}
            oninput={() => app.scheduleSave()}
          />
          <span class="muted">s</span>
        {/if}
      </div>
    </div>
    {#if app.issueFor("replay.duration_secs")}<p class="field-error">{app.issueFor("replay.duration_secs")}</p>{/if}
    <div class="setting">
      <div class="label"><span>Short clips</span><span class="hint">How much the shortcut for short clips saves ({s.hotkeys.save_short_replay ?? "not set"}).</span></div>
      <div class="row">
        <input class="input num" class:invalid={!!app.issueFor("replay.short_secs")} type="number" min="5" max="1800" aria-label="Short clip length" bind:value={s.replay.short_secs} oninput={() => app.scheduleSave()} />
        <span class="muted">s</span>
      </div>
    </div>
    {#if app.issueFor("replay.short_secs")}<p class="field-error">{app.issueFor("replay.short_secs")}</p>
    {:else if s.replay.short_secs > s.replay.duration_secs}<p class="warn-text hint">Longer than the replay length, so it saves the same.</p>{/if}
    <div class="setting">
      <div class="label">
        <span>Memory limit</span>
        <span class="hint">
          {#if replayBytes != null}
            This length needs up to {formatBytes(replayBytes)} at the profile's peak bitrate.
            {#if replayBytes > capBytes}<span class="warn-text">That's more than the limit, so the buffer will hold less than the full length.</span>{/if}
          {:else}
            Quality-based rate control has no fixed bitrate, so memory use depends on the content.
          {/if}
        </span>
      </div>
      <div class="row">
        <input class="input num" type="number" min="64" step="64" bind:value={s.replay.max_memory_mb} oninput={() => app.scheduleSave()} />
        <span class="muted">MB</span>
      </div>
    </div>
    {#if app.issueFor("replay.max_memory_mb")}<p class="field-error">{app.issueFor("replay.max_memory_mb")}</p>{/if}
    <div class="setting">
      <div class="label"><span>Replay profile</span><span class="hint">{videoSummary(replayProfile)} · {rcSummary(replayProfile)}</span></div>
      <select class="input" bind:value={s.replay.profile_id} onchange={() => app.scheduleSave()}>
        {#each s.profiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      </select>
    </div>
  </section>

  <section class="card">
    <h2>Manual recording</h2>
    <div class="setting">
      <div class="label"><span>Recording profile</span><span class="hint">{videoSummary(recordProfile)} · {rcSummary(recordProfile)}</span></div>
      <select class="input" bind:value={s.recording.profile_id} onchange={() => app.scheduleSave()}>
        {#each s.profiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      </select>
    </div>
    {#if recordProfile}<div class="estimates"><SizeEstimates profile={recordProfile} tracks={audioTracks} /></div>{/if}
  </section>

  <section class="card">
    <h2>Audio</h2>
    <AudioSettings />
  </section>

  <section class="card">
    <ProfileList tracks={audioTracks} />
  </section>
</div>

<style>
  .stack {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 860px;
  }
  .card h2 {
    margin-bottom: var(--space-2);
  }
  .num {
    width: 96px;
  }
  .warn-text {
    color: var(--warning);
  }
  .estimates {
    margin-top: var(--space-3);
  }
  .hint {
    font-size: var(--fs-s);
  }
</style>
