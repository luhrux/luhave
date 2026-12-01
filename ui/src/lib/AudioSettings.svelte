<script lang="ts">
  import type { Settings } from "./api";
  import { app } from "./state.svelte";
  import { audio } from "./audio.svelte";

  const s = $derived(app.settings as Settings);
  const save = () => app.scheduleSave();

  function statusLabel(source: "system" | "microphone"): { text: string; cls: string } | null {
    const st = audio.of(source);
    if (!st) return null;
    switch (st.state) {
      case "running":
        return source === "microphone" && audio.state.mic_muted ? { text: "Muted", cls: "warnb" } : { text: "Capturing", cls: "okb" };
      case "starting":
        return { text: "Starting…", cls: "" };
      case "error":
        return { text: st.error ?? "Error", cls: "warnb" };
      case "stopped":
        return null;
    }
  }
</script>

<div class="setting">
  <div class="label">
    <span>System audio {#if statusLabel("system")}<span class="badge {statusLabel('system')?.cls}">{statusLabel("system")?.text}</span>{/if}</span>
    <span class="hint">Everything your PC plays on the default output device (game, voice chat, music).</span>
  </div>
  <div class="row">
    {#if s.audio.system.enabled}
      <input type="range" min="0" max="2" step="0.05" bind:value={s.audio.system.volume} onchange={save} aria-label="System audio volume" />
      <span class="mono vol">{Math.round(s.audio.system.volume * 100)}%</span>
    {/if}
    <input type="checkbox" class="switch" bind:checked={s.audio.system.enabled} onchange={save} />
  </div>
</div>

<div class="setting">
  <div class="label">
    <span>Microphone {#if statusLabel("microphone")}<span class="badge {statusLabel('microphone')?.cls}">{statusLabel("microphone")?.text}</span>{/if}</span>
    <span class="hint">The default recording device. Mute it any time with the mute shortcut.</span>
  </div>
  <div class="row">
    {#if s.audio.microphone.enabled}
      <button class="btn" onclick={() => audio.setMuted(!audio.state.mic_muted)}>{audio.state.mic_muted ? "Unmute" : "Mute"}</button>
      <input type="range" min="0" max="2" step="0.05" bind:value={s.audio.microphone.volume} onchange={save} aria-label="Microphone volume" />
      <span class="mono vol">{Math.round(s.audio.microphone.volume * 100)}%</span>
    {/if}
    <input type="checkbox" class="switch" bind:checked={s.audio.microphone.enabled} onchange={save} />
  </div>
</div>

<div class="setting">
  <div class="label">
    <span>Game audio only <span class="badge">Not available yet</span></span>
    <span class="hint">Records only the game's sound, without music or voice chat. Needs game detection (Phase 7).</span>
  </div>
  <input type="checkbox" class="switch" checked={false} disabled />
</div>

<div class="setting">
  <div class="label">
    <span>Separate tracks</span>
    <span class="hint">With system audio and microphone both on, also save each as its own track for editing. Track 1 is always the mix, so normal players sound right.</span>
  </div>
  <input type="checkbox" class="switch" bind:checked={s.audio.separate_tracks} onchange={save} />
</div>
<p class="hint faint">Changes apply to new recordings; the replay buffer restarts with the new setup.</p>

<style>
  .vol {
    width: 44px;
    text-align: right;
  }
  .badge {
    margin-left: 6px;
  }
  .okb {
    color: var(--success);
  }
  .warnb {
    color: var(--warning);
  }
  .hint {
    font-size: var(--fs-s);
  }
</style>
