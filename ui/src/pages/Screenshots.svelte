<script lang="ts">
  import { onMount } from "svelte";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { api, errorMessage, type Screenshot } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { hotkeys } from "../lib/hotkeys.svelte";
  import { formatBytes, formatDate } from "../lib/format";
  import { onLibraryChanged } from "../lib/events";
  import PageHeader from "../lib/PageHeader.svelte";
  import { copyImage } from "../lib/clipboard";

  const PAGE = 60;

  let items = $state<Screenshot[]>([]);
  let total = $state(0);
  let loading = $state(true);
  let taking = $state(false);
  let error = $state<string | null>(null);
  let requestId = 0;

  /** The screenshot shown large (null = grid). */
  let openId = $state<number | null>(null);
  let src = $state<string | null>(null);
  let missing = $state(false);
  let confirmDelete = $state(false);
  let deleting = $state(false);
  /** Shown on the Copy button for a moment after copying. */
  let copied = $state(false);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;

  const index = $derived(items.findIndex((i) => i.id === openId));
  const current = $derived(index >= 0 ? items[index] : null);
  const shortcut = $derived(hotkeys.of("take_screenshot"));
  const gridMin = $derived(
    { small: 180, medium: 240, large: 320 }[app.settings?.appearance.clip_grid_size ?? "medium"],
  );

  async function load(append: boolean, limit = PAGE) {
    const id = ++requestId;
    loading = true;
    try {
      const page = await api.listScreenshots(limit, append ? items.length : 0);
      if (id !== requestId) return; // a newer request superseded this one
      items = append ? [...items, ...page.items] : page.items;
      total = page.total;
    } catch (e) {
      if (id === requestId) error = errorMessage(e);
    } finally {
      if (id === requestId) loading = false;
    }
  }

  onMount(() => {
    void load(false);
    return onLibraryChanged(() => void load(false, Math.min(500, Math.max(PAGE, items.length))));
  });

  async function take() {
    taking = true;
    error = null;
    try {
      await api.takeScreenshot();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      taking = false;
    }
  }

  async function open(s: Screenshot) {
    openId = s.id;
    src = null;
    missing = false;
    confirmDelete = false;
    copied = false;
    error = null;
    try {
      const exists = await api.openScreenshot(s.id);
      if (openId !== s.id) return;
      missing = !exists;
      if (exists) src = convertFileSrc(s.path);
    } catch (e) {
      if (openId === s.id) error = errorMessage(e);
    }
  }

  function close() {
    openId = null;
    src = null;
    error = null;
  }

  function step(by: number) {
    const next = items[index + by];
    if (next) void open(next);
  }

  async function copy() {
    if (!current || !src) return;
    error = null;
    try {
      await copyImage(api.screenshotBytes(current.id));
      copied = true;
      clearTimeout(copiedTimer);
      copiedTimer = setTimeout(() => (copied = false), 2000);
    } catch (e) {
      error = `The screenshot was not copied: ${errorMessage(e)}`;
    }
  }

  async function reveal() {
    if (!current) return;
    error = null;
    try {
      await api.revealScreenshot(current.id);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function remove() {
    if (!current || deleting) return;
    deleting = true;
    error = null;
    const next = items[index + 1] ?? items[index - 1];
    try {
      await api.deleteScreenshot(current.id);
      if (next) await open(next);
      else close();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      deleting = false;
      confirmDelete = false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (!current) return;
    if (e.key === "Escape") {
      if (confirmDelete) confirmDelete = false;
      else close();
    } else if (e.key === "ArrowLeft") step(-1);
    else if (e.key === "ArrowRight") step(1);
    else if (e.key === "Delete") confirmDelete = true;
    else if (e.key === "c" && (e.ctrlKey || e.metaKey) && !window.getSelection()?.toString()) void copy();
    else return;
    e.preventDefault();
  }
</script>

<svelte:window {onkeydown} />

{#if current}
  <div class="bar">
    <button class="btn" onclick={close}>Back</button>
    <p class="muted info">
      {current.game_name ?? "Unknown game"} · {formatDate(current.created_at_ms)} · {current.width} × {current.height} ·
      {formatBytes(current.size_bytes)}
    </p>
    <button class="btn" disabled={index === 0} onclick={() => step(-1)}>Previous</button>
    <button class="btn" disabled={index === items.length - 1} onclick={() => step(1)}>Next</button>
    <button class="btn" disabled={!src} onclick={copy} title="Copy the picture, to paste it into a chat (Ctrl+C)">{copied ? "Copied" : "Copy"}</button>
    <button class="btn" onclick={reveal}>Show in folder</button>
    <button class="btn danger" onclick={() => (confirmDelete = true)}>Delete</button>
  </div>
  {#if confirmDelete}
    <div class="notice warn confirm" role="alertdialog" aria-label="Delete screenshot">
      <span>Move this screenshot to the Recycle Bin?</span>
      <button class="btn" onclick={() => (confirmDelete = false)}>Cancel</button>
      <button class="btn danger" disabled={deleting} onclick={remove}>{deleting ? "Deleting…" : "Move to Recycle Bin"}</button>
    </div>
  {/if}
  {#if error}<p class="field-error" role="alert">{error}</p>{/if}
  {#if missing}
    <p class="muted">The file was moved or deleted outside Luhave: <span class="mono">{current.path}</span></p>
  {:else if src}
    <img class="full" {src} alt="Screenshot from {formatDate(current.created_at_ms)}" onerror={() => (error = "This image could not be shown.")} />
  {/if}
{:else}
  <PageHeader title="Screenshots" subtitle={total === 1 ? "1 screenshot" : `${total} screenshots`}>
    {#snippet actions()}
      <button class="btn" disabled={taking} onclick={take}>{taking ? "Saving…" : "Take screenshot"}</button>
    {/snippet}
  </PageHeader>

  {#if error}<p class="field-error" role="alert">{error}</p>{/if}
  {#if !loading && items.length === 0}
    <div class="empty">
      <h2>No screenshots yet</h2>
      <p class="muted">
        {#if shortcut?.state === "active"}
          Press <span class="mono">{hotkeys.text(shortcut.binding)}</span> in a game to save a picture of what you record.
        {:else if shortcut?.state === "in_use"}
          The shortcut <span class="mono">{hotkeys.text(shortcut.binding)}</span> is used by another program. Choose a different one in Settings.
        {:else}
          Set a screenshot shortcut in Settings to use it inside games.
        {/if}
      </p>
    </div>
  {:else}
    <div class="grid" style="--min: {gridMin}px">
      {#each items as s (s.id)}
        <button class="shot" onclick={() => open(s)} aria-label="Open screenshot from {formatDate(s.created_at_ms)}">
          <div class="thumb">
            {#if s.thumbnail_path}<img src={convertFileSrc(s.thumbnail_path)} alt="" loading="lazy" decoding="async" />
            {:else}<span class="faint">No preview</span>{/if}
          </div>
          <div class="meta">
            <h3>{s.game_name ?? "Unknown game"}</h3>
            <p class="faint">{formatDate(s.created_at_ms)} · {formatBytes(s.size_bytes)}</p>
          </div>
        </button>
      {/each}
    </div>
    {#if items.length < total}
      <div class="more"><button class="btn" disabled={loading} onclick={() => load(true)}>Load more</button></div>
    {/if}
  {/if}
{/if}

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    margin-bottom: var(--space-3);
  }
  .info {
    flex: 1 1 200px;
    padding: 0 var(--space-2);
  }
  .confirm {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
    margin-bottom: var(--space-3);
  }
  .confirm span {
    flex: 1;
  }
  .full {
    display: block;
    max-width: 100%;
    max-height: calc(100vh - 150px);
    margin: 0 auto;
    border-radius: var(--radius-m);
  }
  .empty {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-6) 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--min), 1fr));
    gap: var(--space-4);
  }
  .shot {
    border-radius: var(--radius-m);
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--border);
    padding: 0;
    text-align: left;
    cursor: pointer;
    transition: border-color var(--t-fast);
  }
  .shot:hover,
  .shot:focus-visible {
    border-color: var(--accent);
    outline: none;
  }
  .thumb {
    aspect-ratio: 16 / 9;
    background: var(--surface-3);
    display: grid;
    place-items: center;
    overflow: hidden;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .meta {
    padding: var(--space-2) var(--space-3) var(--space-3);
  }
  .meta h3 {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta p {
    font-size: var(--fs-s);
  }
  .more {
    display: flex;
    justify-content: center;
    padding: var(--space-5);
  }
</style>
