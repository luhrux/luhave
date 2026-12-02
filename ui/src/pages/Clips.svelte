<script lang="ts">
  import { api, errorMessage, type Clip, type ClipKind, type ClipSort } from "../lib/api";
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

  const gridMin = $derived(
    { small: 180, medium: 240, large: 320 }[app.settings?.appearance.clip_grid_size ?? "medium"],
  );
</script>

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
</div>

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
      <button class="clip" onclick={() => (app.openClipId = clip.id)}>
        <div class="thumb">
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
