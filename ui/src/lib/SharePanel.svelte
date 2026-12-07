<script lang="ts">
  // Share link of a clip: what will be uploaded, the progress, and the link with Copy / Open / Delete.
  import { onMount } from "svelte";
  import { api, errorMessage, type Clip, type ShareInfo, type ShareLink, type ShareProgress } from "./api";
  import { copyText } from "./clipboard";
  import { onShareProgress } from "./events";
  import { formatDate } from "./format";

  let { clip, onclose, ontrim }: { clip: Clip; onclose: () => void; ontrim: () => void } = $props();

  let info = $state<ShareInfo | null>(null);
  let link = $state<ShareLink | null>(null);
  let progress = $state<ShareProgress | null>(null);
  let working = $state(false);
  /** Started before this viewer was opened: the end comes as an event. */
  let watching = $state(false);
  let deleting = $state(false);
  let confirmDelete = $state(false);
  let error = $state<string | null>(null);
  let copied = $state(false);

  const until = (ms: number) => formatDate(ms);
  const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  const busyElsewhere = $derived(info?.busy_with != null && info.busy_with !== clip.id);

  async function load() {
    error = null;
    try {
      info = await api.shareInfo(clip.id);
      link = info.link;
      // Started earlier and still running (the viewer was closed meanwhile).
      if (info.busy_with === clip.id && !working) {
        watching = working = true;
        progress = { clip_id: clip.id, stage: "preparing", percent: 0 };
      }
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function make() {
    working = true;
    error = null;
    progress = { clip_id: clip.id, stage: "preparing", percent: 0 };
    try {
      link = await api.shareClip(clip.id);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      working = false;
      progress = null;
    }
  }

  async function copy() {
    if (!link) return;
    try {
      await copyText(link.url);
      copied = true;
      setTimeout(() => (copied = false), 2000);
    } catch (e) {
      error = `Could not copy the link: ${errorMessage(e)}`;
    }
  }

  async function open() {
    if (!link) return;
    try {
      await api.shareOpen(link.id);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function remove() {
    if (!link) return;
    deleting = true;
    error = null;
    try {
      await api.shareDelete(link.id);
      link = null;
      confirmDelete = false;
      await load();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      deleting = false;
    }
  }

  onMount(() => {
    void load();
    return onShareProgress((p) => {
      if (p.clip_id !== clip.id || !working) return;
      if (p.stage === "done" || p.stage === "failed") {
        if (watching) {
          watching = working = false;
          progress = null;
          void load().then(() => {
            if (p.stage === "failed") error = "Sharing this clip was stopped or did not work.";
          });
        }
      } else progress = p;
    });
  });
</script>

<div class="notice share" role="region" aria-label="Share link">
  <div class="body">
    {#if link}
      <div class="row link">
        <input class="input selectable" readonly value={link.url} aria-label="Link" onfocus={(e) => e.currentTarget.select()} />
        <button class="btn primary" onclick={copy}>{copied ? "Copied" : "Copy"}</button>
        <button class="btn" onclick={open}>Open</button>
      </div>
      {#if confirmDelete}
        <div class="row">
          <span class="grow">Take this clip offline now? The link stops working.</span>
          <button class="btn" onclick={() => (confirmDelete = false)}>Keep it</button>
          <button class="btn danger" disabled={deleting} onclick={remove}>{deleting ? "Deleting…" : "Delete link"}</button>
        </div>
      {:else}
        <div class="row">
          <span class="muted grow">Anyone with the link can watch it, until {until(link.expires_at_ms)}. Then it is deleted.</span>
          <button class="btn danger" onclick={() => (confirmDelete = true)}>Delete link</button>
          <button class="btn" onclick={onclose}>Close</button>
        </div>
      {/if}
    {:else if working && progress}
      <div class="row">
        <span class="grow" role="status">
          {progress.stage === "preparing" ? "Making the 720p copy…" : "Uploading…"} {progress.percent}%
        </span>
        <button class="btn" onclick={() => api.shareCancel()}>Stop</button>
      </div>
      <div class="meter" aria-hidden="true">
        <div class="fill" style="width: {progress.stage === 'preparing' ? progress.percent / 2 : 50 + progress.percent / 2}%"></div>
      </div>
    {:else if !info}
      <span class="muted" role="status">{error ? "" : "Looking at the clip…"}</span>
    {:else if busyElsewhere}
      <div class="row">
        <span class="grow">Another clip is being shared. Wait until it is done.</span>
        <button class="btn" onclick={load}>Look again</button>
        <button class="btn" onclick={onclose}>Close</button>
      </div>
    {:else if info.too_long}
      <div class="row">
        <span class="grow">
          This clip is too long for a link: links can be at most {clock(info.max_seconds ?? 0)} ({info.max_mb} MB). Trim it first; the
          original stays.
        </span>
        <button class="btn" onclick={ontrim}>Trim</button>
        <button class="btn" onclick={onclose}>Close</button>
      </div>
    {:else if !info.available}
      <div class="row">
        <span class="grow selectable">{info.reason}</span>
        <button class="btn" onclick={onclose}>Close</button>
      </div>
    {:else}
      <div class="row">
        <span class="grow">
          Luhave uploads a lighter copy ({info.height}p, {info.fps} fps, about {Math.max(1, Math.round(info.estimated_mb ?? 0))} MB).
          Anyone with the link can watch it for {info.keep_days} days; then it is deleted. Your clip stays as it is.
        </span>
        <button class="btn" onclick={onclose}>Cancel</button>
        <button class="btn primary" onclick={make}>Make link</button>
      </div>
    {/if}
    {#if error}<p class="field-error selectable" role="alert">{error}</p>{/if}
  </div>
</div>

<style>
  .share {
    margin-bottom: var(--space-3);
  }
  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-width: 0;
  }
  .row {
    flex-wrap: wrap;
  }
  .grow {
    flex: 1;
    min-width: 200px;
  }
  .link .input {
    flex: 1;
    min-width: 200px;
  }
  .btn.danger {
    color: var(--danger);
  }
  .meter {
    height: 4px;
    border-radius: 2px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    transition: width var(--t-fast);
  }
</style>
