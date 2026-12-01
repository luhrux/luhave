<script lang="ts">
  import { api, errorMessage, type DurationEstimate, type RecordingProfile, type Settings } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { formatBytes, formatMbps, formatSeconds } from "../lib/format";
  import PageHeader from "../lib/PageHeader.svelte";
  import NotYet from "../lib/NotYet.svelte";
  import RecordControl from "../lib/RecordControl.svelte";
  import ReplayControl from "../lib/ReplayControl.svelte";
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

  let estimates = $state<DurationEstimate[]>([]);
  let estimateError = $state<string | null>(null);
  $effect(() => {
    const p = recordProfile;
    const tracks = audioTracks;
    if (!p) return;
    api.sizeEstimates($state.snapshot(p) as RecordingProfile, tracks).then(
      (r) => ((estimates = r), (estimateError = null)),
      (e) => (estimateError = errorMessage(e)),
    );
  });

  function setDuration(secs: number) {
    customDuration = false;
    s.replay.duration_secs = secs;
    app.scheduleSave();
  }

  function rcSummary(p: RecordingProfile | undefined): string {
    if (!p) return "—";
    const rc = p.video.rate_control;
    switch (rc.mode) {
      case "cbr":
        return `CBR · ${formatMbps(rc.bitrate_kbps)}`;
      case "vbr":
        return `VBR · ${formatMbps(rc.target_kbps)} target, ${formatMbps(rc.max_kbps)} max`;
      case "cqp":
        return `CQP · QP ${rc.qp}`;
      case "cq":
        return `CQ · quality ${rc.quality}${rc.max_kbps ? `, ${formatMbps(rc.max_kbps)} cap` : ""}`;
      case "crf":
        return `CRF · ${rc.crf}`;
    }
  }

  function videoSummary(p: RecordingProfile | undefined): string {
    if (!p) return "—";
    const v = p.video;
    const res = v.resolution.kind === "native" ? "Native resolution" : `${v.resolution.width}×${v.resolution.height}`;
    return `${res} · ${v.fps} FPS · ${v.codec.toUpperCase()} · encoder: ${v.encoder}`;
  }
</script>

<PageHeader title="Recording" subtitle="Instant replay and manual recording" />

<div class="stack">
  <section class="card">
    <h2>Record</h2>
    <RecordControl />
    <p class="hint faint">
      Records the primary display and the audio sources below, using the recording profile.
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
      <div class="label"><span>Replay length</span><span class="hint">How much is saved when you press the replay hotkey.</span></div>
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
    <div class="estimates">
      <h3>Estimated file size</h3>
      <p class="hint faint">
        Based on {recordProfile?.video.rate_control.mode === "vbr" ? "the VBR target bitrate. VBR files vary with scene complexity" : "the configured bitrate"},
        with {audioTracks} audio track{audioTracks === 1 ? "" : "s"} at {recordProfile?.audio.bitrate_kbps ?? 0} kbps each.
      </p>
      {#if estimateError}
        <p class="field-error">{estimateError}</p>
      {:else}
        <table class="plain">
          <tbody>
            {#each estimates as e (e.seconds)}
              <tr>
                <td class="muted">{formatSeconds(e.seconds)}</td>
                <td>
                  {#if e.estimate.kind === "approx"}≈ {formatBytes(e.estimate.bytes)}
                  {:else if e.estimate.kind === "at_most"}up to {formatBytes(e.estimate.bytes)}
                  {:else}<span class="faint">Varies with content (quality-based mode)</span>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  </section>

  <section class="card">
    <h2>Audio</h2>
    <AudioSettings />
  </section>

  <NotYet phase={5} what="Profile editor: codec, encoder, bitrate (Mbps), rate-control mode, presets and advanced encoder options, plus create, duplicate, import and export of profiles." />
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
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .hint {
    font-size: var(--fs-s);
  }
</style>
