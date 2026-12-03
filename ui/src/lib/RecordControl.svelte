<script lang="ts">
  // Start/stop button, live timer, errors and the result of the last recording.
  import { api } from "./api";
  import { recording } from "./recording.svelte";
  import { describe, encoders } from "./encoders.svelte";
  import { sourceLabel } from "./source.svelte";
  import { app } from "./state.svelte";
  import { formatBytes, formatDuration } from "./format";

  let { compact = false }: { compact?: boolean } = $props();

  const st = $derived(recording.state);
  const enc = $derived(describe(encoders.status?.recording, !encoders.status?.report));
  const probing = $derived(!encoders.status?.report);
</script>

<div class="rec" class:compact>
  <div class="row main">
    <button
      class="btn rec-btn"
      class:active={st?.active}
      disabled={recording.busy || (!st?.active && (probing || !enc.ok))}
      onclick={() => recording.toggle()}
    >
      <span class="led" class:on={st?.active && !st.paused}></span>
      {#if recording.busy && !st?.active}Starting…{:else if st?.active}Stop recording{:else}Start recording{/if}
    </button>
    {#if st?.active}
      <button class="btn rec-btn" disabled={recording.busy} onclick={() => recording.togglePause()}>{st.paused ? "Resume" : "Pause"}</button>
      <span class="timer mono">{formatDuration(recording.elapsedMs)}</span>
      {#if st.paused}<span class="warn">Paused</span>{/if}
      <span class="faint">{st.profile_name} · {st.encoder}</span>
    {:else if probing}
      <span class="faint">Testing encoders…</span>
    {:else if !enc.ok}
      <span class="warn">{enc.text}</span>
    {:else}
      <span class="faint">{sourceLabel(app.settings?.capture.source)} · {enc.text}</span>
    {/if}
  </div>

  {#if st?.error}
    <p class="field-error selectable">{st.error}</p>
  {/if}

  {#if !compact && st?.last && !st.active}
    {@const s = st.last.summary}
    <div class="last">
      <div class="row between">
        <strong>Last recording</strong>
        <button class="btn" onclick={() => api.openFolder("clips")}>Open folder</button>
      </div>
      <p class="mono faint selectable path">{s.output}</p>
      <table class="plain">
        <tbody>
          <tr><td class="muted">Length</td><td>{formatDuration((s.encoded_frames / s.fps) * 1000)} · {s.width}×{s.height} · {s.fps} FPS · {s.encoder}</td></tr>
          <tr><td class="muted">Size</td><td>{formatBytes(s.bytes)}</td></tr>
          <tr>
            <td class="muted">Frames</td>
            <td>
              {s.encoded_frames} written ({s.repeated_frames} repeated because the screen did not change)
              {#if s.dropped_pool_exhausted + s.skipped_ticks + s.convert_errors > 0}
                <div class="warn">
                  {s.dropped_pool_exhausted} dropped (encoder busy) · {s.skipped_ticks} skipped (fell behind) · {s.convert_errors} conversion errors
                </div>
              {:else}
                <span class="ok"> · no dropped frames</span>
              {/if}
            </td>
          </tr>
        </tbody>
      </table>
      {#if st.last.clip_id == null}
        <p class="warn">The file was saved but could not be added to the clip library.</p>
      {/if}
    </div>
  {/if}
</div>

<style>
  .rec {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  .main {
    flex-wrap: wrap;
  }
  .rec-btn {
    height: calc(var(--control-h) + 6px);
    padding: 0 var(--space-4);
    font-weight: 600;
  }
  .rec-btn.active {
    border-color: var(--danger);
    color: var(--danger);
  }
  .led {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--danger);
    opacity: 0.85;
  }
  .led.on {
    animation: pulse 1.2s ease-in-out infinite;
  }
  :global(:root[data-reduce-motion="true"]) .led.on {
    animation: none;
  }
  @keyframes pulse {
    50% {
      opacity: 0.3;
    }
  }
  .timer {
    font-size: 18px;
    font-weight: 600;
  }
  .warn {
    color: var(--warning);
  }
  .ok {
    color: var(--success);
  }
  .between {
    justify-content: space-between;
  }
  .last {
    border-top: 1px solid var(--border);
    padding-top: var(--space-3);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .path {
    word-break: break-all;
    font-size: var(--fs-s);
  }
</style>
