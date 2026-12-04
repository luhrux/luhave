<script lang="ts">
  // A newer version: what is new, and the button that installs it.
  import { api } from "./api";
  import { updates } from "./updates.svelte";

  let { onlater }: { onlater?: () => void } = $props();
  const u = $derived(updates.state);
  const busy = $derived(u?.phase === "downloading" || u?.phase === "installing");
</script>

{#if u?.version && (u.phase === "available" || busy)}
  <div class="update">
    <strong>Luhave {u.version} is available</strong>
    {#if u.notes}<p class="notes selectable">{u.notes}</p>{/if}
    {#if u.phase === "downloading"}
      <p class="muted" role="status">Downloading…{u.progress === null ? "" : ` ${u.progress}%`}</p>
    {:else if u.phase === "installing"}
      <p class="muted" role="status">Installing. Luhave starts again by itself.</p>
    {:else}
      {#if !u.can_install}<p class="muted">This copy cannot update itself. Download the new version and replace it; keep its data folder.</p>{/if}
      <div class="row">
        {#if u.can_install}<button class="btn primary" onclick={() => api.installUpdate()}>Update and restart</button>{/if}
        <button class="btn" onclick={updates.openPage}>Open download page</button>
        {#if onlater}<button class="btn" onclick={onlater}>Later</button>{/if}
      </div>
    {/if}
    {#if u.error}<p class="field-error selectable" role="alert">{u.error}</p>{/if}
    {#if updates.pageError}<p class="field-error selectable" role="alert">{updates.pageError}</p>{/if}
  </div>
{/if}

<style>
  .update {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .notes {
    white-space: pre-line;
    max-height: 160px;
    overflow-y: auto;
  }
</style>
