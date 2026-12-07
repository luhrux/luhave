<script lang="ts">
  import { api, errorMessage, type BatchResult, type Clip, type ClipKind, type ClipSort } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { formatBytes, formatDate, formatDuration } from "../lib/format";
  import PageHeader from "../lib/PageHeader.svelte";
  import Icon from "../lib/Icon.svelte";
  import { onMount } from "svelte";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { onLibraryChanged, onThumbnailReady } from "../lib/events";
  import Player from "../lib/Player.svelte";

  const PAGE = 60;

  let search = $state("");
  let sort = $state<ClipSort>("newest");
  let kind = $state<ClipKind | "all">("all");
  let favoritesOnly = $state(false);
  let gameId = $state<number | null>(null);
  let games = $state<{ id: number; name: string }[]>([]);

  async function loadGames() {
    try {
      games = await api.libraryGames();
      if (!games.some((g) => g.id === gameId)) gameId = null;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  let items = $state<Clip[]>([]);
  let total = $state(0);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let requestId = 0;

  async function load(append: boolean, limit = PAGE) {
    const id = ++requestId;
    loading = true;
    try {
      const page = await api.listClips({
        search: search.trim() || null,
        game_id: gameId,
        kind: kind === "all" ? null : kind,
        favorites_only: favoritesOnly,
        sort,
        limit,
        offset: append ? items.length : 0,
      });
      if (id !== requestId) return; // a newer query superseded this one
      items = append ? [...items, ...page.items] : page.items;
      total = page.total;
      // Only clips on screen stay selected, so an action never touches a clip you cannot see.
      const shown = new Set(items.map((c) => c.id));
      selected = new Set([...selected].filter((id) => shown.has(id)));
      error = null;
    } catch (e) {
      if (id === requestId) error = errorMessage(e);
    } finally {
      if (id === requestId) loading = false;
    }
  }

  // Re-query when filters change (search debounced).
  let debounce: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    void [search, sort, kind, favoritesOnly, gameId];
    clearTimeout(debounce);
    debounce = setTimeout(() => void load(false), 150);
    return () => clearTimeout(debounce);
  });

  onMount(() => {
    // Keep everything already loaded on screen when the library changes.
    void loadGames();
    const offLib = onLibraryChanged(() => {
      void loadGames();
      void load(false, Math.min(500, Math.max(PAGE, items.length)));
    });
    const offThumb = onThumbnailReady(({ id, path }) => {
      const c = items.find((i) => i.id === id);
      if (c) c.thumbnail_path = path;
    });
    return () => {
      offLib();
      offThumb();
    };
  });

  // Selecting several clips: click "Select", or Ctrl+click a clip. Shift+click selects a range.
  let selecting = $state(false);
  let selected = $state(new Set<number>());
  let lastClicked: number | null = null;
  let busy = $state(false);
  let confirmDelete = $state(false);
  let batchErrors = $state<string[]>([]);

  const selectedClips = $derived(items.filter((c) => selected.has(c.id)));
  const allFavorite = $derived(selectedClips.length > 0 && selectedClips.every((c) => c.favorite));
  const recycleBin = $derived(app.linux ? "Trash" : "Recycle Bin");

  function stopSelecting() {
    selecting = false;
    selected = new Set();
    confirmDelete = false;
    lastClicked = null;
  }

  function toggle(id: number, range: boolean) {
    const next = new Set(selected);
    const at = items.findIndex((c) => c.id === id);
    const from = lastClicked === null ? -1 : items.findIndex((c) => c.id === lastClicked);
    if (range && from >= 0 && at >= 0) {
      const [a, b] = from < at ? [from, at] : [at, from];
      for (const c of items.slice(a, b + 1)) next.add(c.id);
    } else if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    lastClicked = id;
    selected = next;
    confirmDelete = false;
  }

  function clickClip(e: MouseEvent, id: number) {
    if (!selecting && (e.ctrlKey || e.metaKey || e.shiftKey)) {
      selecting = true;
      batchErrors = [];
    }
    if (selecting) toggle(id, e.shiftKey);
    else app.openClipId = id;
  }

  function selectAll() {
    selected = selectedClips.length === items.length ? new Set() : new Set(items.map((c) => c.id));
    confirmDelete = false;
  }

  async function run(action: (ids: number[]) => Promise<BatchResult>, after?: () => void) {
    if (busy || selectedClips.length === 0) return;
    busy = true;
    batchErrors = [];
    try {
      const r = await action(selectedClips.map((c) => c.id));
      batchErrors = r.errors;
      if (r.errors.length === 0) after?.();
    } catch (e) {
      batchErrors = [errorMessage(e)];
    } finally {
      busy = false;
      confirmDelete = false;
    }
  }

  const setFavorite = () => run((ids) => api.setClipsFavorite(ids, !allFavorite));
  const remove = () => run((ids) => api.deleteClips(ids), stopSelecting);

  function onkeydown(e: KeyboardEvent) {
    if (app.openClipId !== null || !selecting) return;
    if (e.target instanceof HTMLElement && e.target.matches("input, select, textarea")) return;
    if (e.key === "Escape") {
      e.preventDefault();
      if (confirmDelete) confirmDelete = false;
      else stopSelecting();
    } else if (e.key === "a" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      selected = new Set(items.map((c) => c.id));
    }
  }

  const gridMin = $derived(
    { small: 180, medium: 240, large: 320 }[app.settings?.appearance.clip_grid_size ?? "medium"],
  );
</script>

<svelte:window {onkeydown} />

{#if app.openClipId !== null}
  <Player clipId={app.openClipId} onclose={() => (app.openClipId = null)} onopen={(id) => (app.openClipId = id)} />
{:else}
<PageHeader title="Clips" subtitle={total === 1 ? "1 clip" : `${total} clips`} />

<div class="toolbar">
  <label class="search">
    <Icon name="search" size={16} />
    <input class="input" placeholder="Search titles and games" bind:value={search} />
  </label>
  {#if games.length > 0}
    <select class="input" bind:value={gameId} aria-label="Game">
      <option value={null}>All games</option>
      {#each games as g (g.id)}<option value={g.id}>{g.name}</option>{/each}
    </select>
  {/if}
  <select class="input" bind:value={kind} aria-label="Type">
    <option value="all">All types</option>
    <option value="replay">Replays</option>
    <option value="recording">Recordings</option>
    <option value="export">Exports</option>
  </select>
  <select class="input" bind:value={sort} aria-label="Sort">
    <option value="newest">Newest first</option>
    <option value="oldest">Oldest first</option>
    <option value="largest">Largest</option>
    <option value="longest">Longest</option>
    <option value="title">Title</option>
  </select>
  <label class="row fav">
    <input type="checkbox" class="switch" bind:checked={favoritesOnly} />
    <span>Favorites</span>
  </label>
  {#if items.length > 0 && !selecting}
    <button class="btn" onclick={() => { selecting = true; batchErrors = []; }}><Icon name="check" size={16} /> Select</button>
  {/if}
</div>

{#if selecting}
  <div class="selectbar" role="toolbar" aria-label="Selected clips">
    <span class="count">{selectedClips.length === 0 ? "Click clips to select them" : selectedClips.length === 1 ? "1 clip selected" : `${selectedClips.length} clips selected`}</span>
    <button class="btn" onclick={selectAll}>{selectedClips.length === items.length ? "Select none" : "Select all"}</button>
    <span class="grow"></span>
    <button class="btn" disabled={busy || selectedClips.length === 0} onclick={setFavorite}>
      <Icon name="star" size={16} /> {allFavorite ? "Remove favorite" : "Favorite"}
    </button>
    <button class="btn danger" disabled={busy || selectedClips.length === 0} onclick={() => (confirmDelete = true)}>Delete</button>
    <button class="btn" onclick={stopSelecting}>Done</button>
  </div>
  {#if confirmDelete && selectedClips.length > 0}
    <div class="notice warn confirm" role="alertdialog" aria-label="Delete clips">
      <span class="grow">Move {selectedClips.length === 1 ? `“${selectedClips[0]?.title}”` : `${selectedClips.length} clips`} to the {recycleBin}?</span>
      <button class="btn" onclick={() => (confirmDelete = false)}>Cancel</button>
      <button class="btn danger" disabled={busy} onclick={remove}>{busy ? "Deleting…" : `Move to ${recycleBin}`}</button>
    </div>
  {/if}
{/if}
{#if batchErrors.length > 0}
  <div class="field-error batch-errors" role="alert">
    {#each batchErrors.slice(0, 3) as e}<p>{e}</p>{/each}
    {#if batchErrors.length > 3}<p>…and {batchErrors.length - 3} more.</p>{/if}
  </div>
{/if}

{#if error}
  <p class="field-error">{error}</p>
{:else if !loading && items.length === 0}
  <div class="empty">
    {#if search || kind !== "all" || favoritesOnly || gameId !== null}
      <p class="muted">No clips match these filters.</p>
    {:else}
      <h2>No clips yet</h2>
      <p class="muted">Recordings appear here when you stop them. Start one from the Recording page.</p>
    {/if}
  </div>
{:else}
  <div class="grid" style="--min: {gridMin}px">
    {#each items as clip (clip.id)}
      <button
        class="clip"
        class:selected={selected.has(clip.id)}
        aria-pressed={selecting ? selected.has(clip.id) : undefined}
        onclick={(e) => clickClip(e, clip.id)}
      >
        <div class="thumb">
          {#if selecting}<span class="tick" class:on={selected.has(clip.id)}>{#if selected.has(clip.id)}<Icon name="check" size={14} />{/if}</span>{/if}
          {#if clip.thumbnail_path}<img src={convertFileSrc(clip.thumbnail_path)} alt="" loading="lazy" decoding="async" />{/if}
          <span class="duration">{formatDuration(clip.duration_ms)}</span>
          {#if clip.favorite}<span class="fav-mark"><Icon name="star" size={14} /></span>{/if}
        </div>
        <div class="meta">
          <h3 title={clip.title}>{clip.title}</h3>
          <p class="faint">
            {clip.game_name ?? "Unknown game"} · {formatDate(clip.created_at_ms)}
          </p>
          <p class="faint">
            {clip.height ? `${clip.height}p` : ""}{clip.fps ? ` ${Math.round(clip.fps)} FPS` : ""} · {formatBytes(clip.size_bytes)}
          </p>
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
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
    align-items: center;
    margin-bottom: var(--space-4);
  }
  .search {
    position: relative;
    flex: 1 1 260px;
    display: flex;
    color: var(--text-3);
  }
  .search :global(svg) {
    position: absolute;
    left: 10px;
    top: 50%;
    transform: translateY(-50%);
  }
  .search .input {
    width: 100%;
    padding-left: 34px;
  }
  .fav {
    gap: var(--space-2);
    cursor: pointer;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-3);
    padding: var(--space-6) 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--min), 1fr));
    gap: var(--space-4);
  }
  .clip {
    border-radius: var(--radius-m);
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--border);
    padding: 0;
    text-align: left;
    cursor: pointer;
    transition: border-color var(--t-fast);
  }
  .clip:hover,
  .clip:focus-visible {
    border-color: var(--accent);
    outline: none;
  }
  .clip.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, var(--surface));
  }
  .tick {
    position: absolute;
    right: 6px;
    top: 6px;
    z-index: 1;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 2px solid #fff;
    background: rgb(0 0 0 / 0.35);
    color: #fff;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .tick.on {
    background: var(--accent);
    border-color: var(--accent);
  }
  .selectbar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
    align-items: center;
    padding: var(--space-2) var(--space-3);
    margin-bottom: var(--space-3);
    border-radius: var(--radius-m);
    border: 1px solid var(--accent);
    background: color-mix(in srgb, var(--accent) 8%, var(--surface));
    position: sticky;
    top: 0;
    z-index: 2;
  }
  .count {
    font-weight: 600;
  }
  .grow {
    flex: 1;
  }
  .confirm {
    align-items: center;
    margin-bottom: var(--space-3);
  }
  .batch-errors {
    margin-bottom: var(--space-3);
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .thumb {
    aspect-ratio: 16 / 9;
    background: var(--surface-3);
    position: relative;
  }
  .duration {
    position: absolute;
    right: 6px;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: 4px;
    background: rgb(0 0 0 / 0.7);
    color: #fff;
    font-size: var(--fs-s);
  }
  .fav-mark {
    position: absolute;
    left: 6px;
    top: 6px;
    color: var(--warning);
  }
  .meta {
    padding: var(--space-2) var(--space-3) var(--space-3);
    display: flex;
    flex-direction: column;
    gap: 2px;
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
