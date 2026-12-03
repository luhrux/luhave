<script lang="ts">
  // Instant-replay buffer status and the Save replay button.
  import { replay } from "./replay.svelte";
  import { formatBytes, formatSeconds } from "./format";
  import { app } from "./state.svelte";

  let { compact = false }: { compact?: boolean } = $props();

  const st = $derived(replay.state);
  const s = $derived(st?.status);
  const fill = $derived(s && s.target_secs > 0 ? Math.min(1, s.buffered_secs / s.target_secs) : 0);
  /** True when the memory cap, not the duration, limits the buffer. */
  const memLimited = $derived(!!s && s.buffered_secs + 1.5 < s.target_secs && s.buffered_bytes >= s.max_bytes * 0.95);

  /** Shorter clips to offer next to the full length. */
  const lengths = $derived([15, 30, 60, 120, 300, 600].filter((l) => l < (s?.target_secs ?? 0)));

  function enable() {
    if (!app.settings) return;
    app.settings.replay.enabled = true;
    app.scheduleSave();
  }
</script>

<div class="replay" class:compact>
  {#if !st}
    <span class="faint">Loading…</span>
  {:else if !st.enabled}
    <div class="row">
      <span class="faint">Instant replay is off.</span>
      <button class="btn" onclick={enable}>Turn on</button>
    </div>
  {:else if st.error}
    <p class="warn selectable">{st.error}</p>
  {:else if st.waiting_for_game}
    <span class="faint">Instant replay starts when a game does.</span>
  {:else if st.waiting_for_encoders || !s?.active}
    <span class="faint">Starting the replay buffer…</span>
  {:else}
    <div class="row main">
      <button class="btn primary save" disabled={replay.saving || s.buffered_secs < 0.5} onclick={() => replay.save()}>
        {replay.saving ? "Saving…" : `Save last ${formatSeconds(s.target_secs)}`}
      </button>
      <div class="buffer">
        <div class="meter"><div style="width: {fill * 100}%"></div></div>
        <span class="faint small">
          {s.buffered_secs.toFixed(1)} / {s.target_secs} s buffered · {formatBytes(s.buffered_bytes)} in memory
          {#if !compact}· {s.width}×{s.height} {s.fps} FPS · {s.encoder}{/if}
        </span>
      </div>
    </div>
    {#if lengths.length > 0}
      <div class="row shorter">
        <span class="faint small">Or only the last</span>
        {#each lengths as l (l)}
          <button class="btn" disabled={replay.saving || s.buffered_secs < 0.5} onclick={() => replay.save(l)} aria-label="Save last {formatSeconds(l)}">{formatSeconds(l)}</button>
        {/each}
      </div>
    {/if}
    {#if memLimited}
      <p class="warn small">The memory limit is reached before the full length. Raise it in Instant replay settings or lower the bitrate.</p>
    {/if}
  {/if}

  {#if replay.saveError}<p class="field-error selectable">{replay.saveError}</p>{/if}
  {#if st?.last_saved && !compact}
    <p class="faint small selectable">
      Last saved: {st.last_saved.output.split(/[\\/]/).pop()} · {st.last_saved.duration_secs.toFixed(1)} s · {formatBytes(st.last_saved.bytes)}
      {#if st.last_saved.clip_id == null}<span class="warn"> (not added to the library)</span>{/if}
    </p>
  {/if}
</div>

<style>
  .replay {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .main {
    flex-wrap: wrap;
    align-items: center;
  }
  .shorter {
    flex-wrap: wrap;
  }
  .save {
    height: calc(var(--control-h) + 6px);
    font-weight: 600;
  }
  .buffer {
    flex: 1;
    min-width: 200px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .meter {
    height: 6px;
    border-radius: 3px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .meter div {
    height: 100%;
    background: var(--accent);
    transition: width 400ms linear;
  }
  .small {
    font-size: var(--fs-s);
  }
  .warn {
    color: var(--warning);
  }
</style>
