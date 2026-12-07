<script lang="ts">
  // Settings: every link that is still online, also of clips deleted since, with Copy / Open / Delete.
  import { onMount } from "svelte";
  import { api, errorMessage, type ShareLink } from "./api";
  import { copyText } from "./clipboard";
  import { onShareProgress } from "./events";
  import { formatBytes, formatDate } from "./format";

  let links = $state<ShareLink[] | null>(null);
  let error = $state<string | null>(null);
  let copied = $state<string | null>(null);
  let confirm = $state<string | null>(null);
  let deleting = $state<string | null>(null);

  async function load() {
    try {
      links = await api.shareList();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function copy(l: ShareLink) {
    try {
      await copyText(l.url);
      copied = l.id;
      setTimeout(() => (copied = copied === l.id ? null : copied), 2000);
    } catch (e) {
      error = `Could not copy the link: ${errorMessage(e)}`;
    }
  }

  async function remove(l: ShareLink) {
    deleting = l.id;
    error = null;
    try {
      await api.shareDelete(l.id);
      confirm = null;
      await load();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      deleting = null;
    }
  }

  onMount(() => {
    void load();
    return onShareProgress((p) => {
      if (p.stage === "done") void load();
    });
  });
</script>

<p class="muted">
  Links show a 720p copy of a clip on a web page, without a download. Each link stays online for 14 days. Make one with
  “Share link” on a clip.
</p>
{#if links && links.length > 0}
  <ul class="links">
    {#each links as l (l.id)}
      <li class="setting">
        <div class="label">
          <span class="title" title={l.title}>{l.title}</span>
          <span class="hint selectable">{l.url} · {formatBytes(l.size_bytes)} · until {formatDate(l.expires_at_ms)}</span>
        </div>
        <div class="row">
          {#if confirm === l.id}
            <button class="btn" onclick={() => (confirm = null)}>Keep it</button>
            <button class="btn danger" disabled={deleting === l.id} onclick={() => remove(l)}>
              {deleting === l.id ? "Deleting…" : "Delete link"}
            </button>
          {:else}
            <button class="btn" onclick={() => copy(l)}>{copied === l.id ? "Copied" : "Copy"}</button>
            <button class="btn" onclick={() => api.shareOpen(l.id).catch((e) => (error = errorMessage(e)))}>Open</button>
            <button class="btn danger" onclick={() => (confirm = l.id)}>Delete</button>
          {/if}
        </div>
      </li>
    {/each}
  </ul>
{:else if links}
  <p class="muted">No links are online.</p>
{/if}
{#if error}<p class="field-error selectable" role="alert">{error}</p>{/if}

<style>
  .links {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .label {
    flex: 1;
  }
  .btn.danger {
    color: var(--danger);
  }
</style>
