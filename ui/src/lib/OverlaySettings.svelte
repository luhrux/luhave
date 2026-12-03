<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api, errorMessage, OVERLAY_STATE_EVENT, type OverlayState, type Settings } from "./api";
  import { app } from "./state.svelte";

  const s = $derived(app.settings as Settings);
  const save = () => app.scheduleSave();
  let status = $state<OverlayState | null>(null);
  let error = $state<string | null>(null);

  const CORNERS: [Settings["overlay"]["corner"], string][] = [
    ["top_left", "Top left"],
    ["top_right", "Top right"],
    ["bottom_left", "Bottom left"],
    ["bottom_right", "Bottom right"],
  ];

  onMount(() => {
    const stop = listen<OverlayState>(OVERLAY_STATE_EVENT, (e) => (status = e.payload));
    api.overlayState().then((v) => (status = v), (e) => (error = errorMessage(e)));
    return () => void stop.then((f) => f());
  });

  async function tryIt() {
    error = null;
    try {
      if (await app.saveNow()) await api.tryOverlay();
    } catch (e) {
      error = errorMessage(e);
    }
  }
</script>

{#if status?.error}
  <p class="field-error selectable">Not available here: {status.error}</p>
{:else}
  <div class="setting">
    <div class="label">
      <span>Show the overlay {#if s.overlay.enabled && status?.hidden}<span class="badge">Hidden with the shortcut</span>{/if}</span>
      <span class="hint">
        A small display in a corner of the screen. It is not recorded, takes no clicks, and nothing is put into the
        game. It cannot appear above games in exclusive fullscreen; use borderless or windowed there.
      </span>
    </div>
    <input type="checkbox" class="switch" aria-label="Show the overlay" bind:checked={s.overlay.enabled} onchange={save} />
  </div>
  {#if s.overlay.enabled}
    <div class="setting">
      <div class="label"><span>Recording time</span><span class="hint">While a recording runs or is paused.</span></div>
      <input type="checkbox" class="switch" aria-label="Recording time" bind:checked={s.overlay.recording} onchange={save} />
    </div>
    <div class="setting">
      <div class="label"><span>Messages</span><span class="hint">A few seconds after a shortcut: clip saved, microphone muted, or what went wrong.</span></div>
      <input type="checkbox" class="switch" aria-label="Messages" bind:checked={s.overlay.messages} onchange={save} />
    </div>
    <div class="setting">
      <div class="label"><span>Corner</span></div>
      <div class="row">
        <select class="input" aria-label="Corner" bind:value={s.overlay.corner} onchange={save}>
          {#each CORNERS as [v, l] (v)}<option value={v}>{l}</option>{/each}
        </select>
        <button class="btn" onclick={tryIt}>Try it</button>
      </div>
    </div>
  {/if}
{/if}
{#if error}<p class="field-error selectable" role="alert">{error}</p>{/if}

<style>
  .badge {
    margin-left: 6px;
  }
</style>
