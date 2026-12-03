<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "./state.svelte";
  import { sources } from "./source.svelte";

  const kind = $derived(app.settings?.capture.source.kind);
  onMount(() => {
    if (!app.linux) void sources.refresh();
  });
</script>

{#if app.linux}
  <div class="setting">
    <div class="label">
      <span>What to record</span>
      <span class="hint">
        Your desktop asks which screen or window Luhave may record, the first time and whenever it needs to ask again.
        Choose here to record something else. Also used for screenshots.
      </span>
    </div>
    <button class="btn" disabled={sources.asking} onclick={() => sources.ask()}>{sources.asking ? "Choose in the window of your desktop…" : "Choose…"}</button>
  </div>
{:else}
<div class="setting">
  <div class="label">
    <span>What to record</span>
    <span class="hint">
      {#if kind === "game"}
        Only the window of the game Luhave detects. Nothing is recorded while no game runs.
      {:else if kind === "window"}
        Only this window, even when others cover it. While it is minimised, the last picture stays.
      {:else}
        Everything shown on this screen. Also used for screenshots.
      {/if}
    </span>
  </div>
  <div class="row">
    <select
      class="input pick"
      aria-label="What to record"
      value={sources.current}
      onfocus={() => sources.refresh()}
      onchange={(e) => sources.choose(e.currentTarget.value)}
    >
      <option value="main_display">Main screen</option>
      <option value="game">The game's window</option>
      {#if sources.missing}<option value={sources.current}>{sources.missing} (not there now)</option>{/if}
      <optgroup label="Screens">
        {#each sources.displays as o (o.key)}<option value={o.key}>{o.label}</option>{/each}
      </optgroup>
      <optgroup label="Windows">
        {#each sources.windows as o (o.key)}<option value={o.key}>{o.label}</option>{/each}
      </optgroup>
    </select>
    <button class="btn" onclick={() => sources.refresh()}>Refresh</button>
  </div>
</div>
{/if}
{#if sources.error}<p class="field-error">{sources.error}</p>{/if}
{#if kind === "game" && !app.linux && !app.settings?.games.enabled}
  <p class="field-error">Game detection is off, so there is no game to record. Turn it on on the Games page.</p>
{/if}

<style>
  .pick {
    width: 300px;
  }
</style>
