<script lang="ts">
  import { onMount } from "svelte";
  import type { Settings } from "./api";
  import DevicePicker from "./DevicePicker.svelte";
  import { app } from "./state.svelte";
  import { audio } from "./audio.svelte";
  import { games } from "./games.svelte";

  const s = $derived(app.settings as Settings);
  const save = () => app.scheduleSave();

  onMount(() => void audio.refreshDevices());

  /** What is recorded of what the computer plays. */
  const sound = $derived(s.audio.game.enabled ? "game" : s.audio.system.enabled ? "system" : "off");
  function setSound(v: "system" | "game" | "off") {
    s.audio.system.enabled = v === "system";
    s.audio.game.enabled = v === "game";
    save();
  }

  function statusLabel(source: "system" | "game" | "microphone"): { text: string; cls: string } | null {
    const st = audio.of(source);
    if (!st) return null;
    switch (st.state) {
      case "running":
        return source === "microphone" && audio.state.mic_muted ? { text: "Muted", cls: "warnb" } : { text: "Capturing", cls: "okb" };
      case "waiting":
        return { text: "No game running", cls: "" };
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
    <span>Computer sound {#if sound !== "off" && statusLabel(sound)}<span class="badge {statusLabel(sound)?.cls}">{statusLabel(sound)?.text}</span>{/if}</span>
    <span class="hint">
      {#if sound === "game"}
        Only the game Luhave detects, without music or voice chat. Silent while no game runs.
      {:else if sound === "system"}
        Everything these speakers or headphones play: game, voice chat, music.
      {:else}
        Nothing the computer plays is recorded.
      {/if}
    </span>
  </div>
  <div class="segmented">
    <button class:active={sound === "system"} onclick={() => setSound("system")}>Everything</button>
    {#if games.state?.supported || sound === "game"}<button class:active={sound === "game"} onclick={() => setSound("game")}>Only the game</button>{/if}
    <button class:active={sound === "off"} onclick={() => setSound("off")}>Off</button>
  </div>
</div>
{#if sound !== "off"}
  <div class="setting sub">
    <div class="row">
      <input type="range" min="0" max="2" step="0.05" bind:value={s.audio[sound].volume} onchange={save} aria-label="Computer sound volume" />
      <span class="mono vol">{Math.round(s.audio[sound].volume * 100)}%</span>
    </div>
    {#if sound === "system"}<DevicePicker which="system" label="Speakers or headphones" />{/if}
  </div>
{/if}
{#if sound === "game" && !s.games.enabled}
  <p class="field-error">Game detection is off, so there is no game to listen to. Turn it on on the Games page.</p>
{/if}

<div class="setting">
  <div class="label">
    <span>Microphone {#if statusLabel("microphone")}<span class="badge {statusLabel('microphone')?.cls}">{statusLabel("microphone")?.text}</span>{/if}</span>
    <span class="hint">Mute it any time with the mute shortcut.</span>
  </div>
  <div class="row">
    <input type="checkbox" class="switch" aria-label="Microphone" bind:checked={s.audio.microphone.enabled} onchange={save} />
  </div>
</div>
{#if s.audio.microphone.enabled}
  <div class="setting sub">
    <div class="row">
      <input type="range" min="0" max="2" step="0.05" bind:value={s.audio.microphone.volume} onchange={save} aria-label="Microphone volume" />
      <span class="mono vol">{Math.round(s.audio.microphone.volume * 100)}%</span>
      <button class="btn" onclick={() => audio.setMuted(!audio.state.mic_muted)}>{audio.state.mic_muted ? "Unmute" : "Mute"}</button>
    </div>
    <DevicePicker which="microphone" label="Microphone device" />
  </div>
{/if}


<div class="setting">
  <div class="label">
    <span>Separate tracks</span>
    <span class="hint">With computer sound and microphone both on, also save each as its own track for editing. Track 1 is always the mix, so normal players sound right.</span>
  </div>
  <input type="checkbox" class="switch" bind:checked={s.audio.separate_tracks} onchange={save} />
</div>
<p class="hint faint">Changes apply to new recordings; the replay buffer restarts with the new setup.</p>

<style>
  .sub {
    border-top: 0;
    padding-top: 0;
  }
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
