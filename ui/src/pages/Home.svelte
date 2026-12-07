<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorMessage, type Clip, type LibraryStats, type StorageInfo } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { formatBytes, formatMbps } from "../lib/format";
  import PageHeader from "../lib/PageHeader.svelte";
  import Icon from "../lib/Icon.svelte";
  import { describe, encoders } from "../lib/encoders.svelte";
  import { games } from "../lib/games.svelte";
  import { recording } from "../lib/recording.svelte";
  import RecordControl from "../lib/RecordControl.svelte";
  import ReplayControl from "../lib/ReplayControl.svelte";
  import { onLibraryChanged, onThumbnailReady } from "../lib/events";
  import ClipCard from "../lib/ClipCard.svelte";
  import { HOME_SECTIONS, ordered } from "../lib/theme";

  let storage = $state<StorageInfo | null>(null);
  let stats = $state<LibraryStats | null>(null);
  let error = $state<string | null>(null);
  /** The boxes in the chosen order, without hidden ones (Settings → Layout). */
  const sections = $derived.by(() => {
    const a = app.settings?.appearance;
    return a ? ordered(a.home_order, HOME_SECTIONS).filter((id) => !a.home_hidden.includes(id)) : [...HOME_SECTIONS];
  });

  /** The newest clips; as many as fit in one row are shown. */
  let recent = $state<Clip[]>([]);

  const clipsDir = $derived(app.settings?.storage.clips_dir ?? app.boot?.paths.default_clips_dir ?? "");
  const replayProfile = $derived(app.settings?.profiles.find((p) => p.id === (games.state?.replay_profile_id ?? app.settings?.replay.profile_id)));
  const recordProfile = $derived(app.settings?.profiles.find((p) => p.id === (games.state?.recording_profile_id ?? app.settings?.recording.profile_id)));

  async function load() {
    try {
      let page;
      [storage, stats, page] = await Promise.all([
        api.storageInfo(clipsDir),
        api.libraryStats(),
        api.listClips({ search: null, game_id: null, kind: null, favorites_only: false, sort: "newest", limit: 8, offset: 0 }),
      ]);
      recent = page.items;
      error = null;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  onMount(() => {
    void load();
    const offLib = onLibraryChanged(() => void load());
    const offThumb = onThumbnailReady(({ id, path }) => {
      const c = recent.find((i) => i.id === id);
      if (c) c.thumbnail_path = path;
    });
    return () => {
      offLib();
      offThumb();
    };
  });

  function openClip(id: number) {
    app.openClipId = id;
    app.page = "clips";
  }

  function bitrateLabel(p: typeof replayProfile): string {
    if (!p) return "—";
    const rc = p.video.rate_control;
    switch (rc.mode) {
      case "cbr":
        return `CBR ${formatMbps(rc.bitrate_kbps)}`;
      case "vbr":
        return `VBR ${formatMbps(rc.target_kbps)}`;
      case "cqp":
        return `CQP ${rc.qp}`;
      case "cq":
        return `CQ ${rc.quality}`;
      case "crf":
        return `CRF ${rc.crf}`;
    }
  }
</script>

<PageHeader title="Home" subtitle="Status at a glance" />

{#snippet capture()}
    <section class="card status">
      <div class="row between">
        <h2>Capture</h2>
        {#if recording.state?.active}
          <span class="badge"><span class="dot rec"></span>{recording.state.paused ? "Recording paused" : "Recording"}</span>
        {:else}
          <span class="badge"><span class="dot"></span>Idle</span>
        {/if}
      </div>
      <ReplayControl compact />
      <RecordControl compact />
      <table class="plain">
        <tbody>
          <tr><td class="muted">Replay profile</td><td>{replayProfile?.name ?? "—"} <span class="faint">· {bitrateLabel(replayProfile)}</span></td></tr>
          <tr><td class="muted">Recording profile</td><td>{recordProfile?.name ?? "—"} <span class="faint">· {bitrateLabel(recordProfile)}</span></td></tr>
          {#each [["Replay encoder", encoders.status?.replay_now], ["Recording encoder", encoders.status?.recording_now]] as const as [label, pe] (label)}
            {@const d = describe(pe, !encoders.status?.report)}
            <tr><td class="muted">{label}</td><td class:faint={!d.ok} class:bad={!d.ok && !!pe}>{d.text}</td></tr>
          {/each}
          <tr><td class="muted">Current game</td><td class:faint={!games.state?.current}>{games.label}</td></tr>
        </tbody>
      </table>
    </section>
{/snippet}

{#snippet recent_()}
    {#if recent.length > 0}
      <section class="recent">
        <div class="row between">
          <h2>Recent clips</h2>
          <button class="btn" onclick={() => (app.page = "clips")}>See all</button>
        </div>
        <div class="recent-row">
          {#each recent as clip (clip.id)}
            <ClipCard {clip} onclick={() => openClip(clip.id)} />
          {/each}
        </div>
      </section>
    {/if}
{/snippet}

{#snippet storage_()}
    <section class="card">
      <div class="row"><Icon name="drive" /><h2>Storage</h2></div>
      {#if error}
        <p class="field-error">{error}</p>
      {:else if storage}
        <p class="big">{storage.available_bytes != null ? formatBytes(storage.available_bytes) : "—"} <span class="muted">free</span></p>
        {#if storage.available_bytes != null && storage.total_bytes}
          <div class="meter"><div style="width: {100 - (storage.available_bytes / storage.total_bytes) * 100}%"></div></div>
        {/if}
        <p class="faint mono selectable path">{storage.path}</p>
      {:else}
        <p class="faint">Checking…</p>
      {/if}
    </section>
{/snippet}

{#snippet library()}
    <section class="card">
      <div class="row"><Icon name="clips" /><h2>Library</h2></div>
      {#if stats}
        <p class="big">{stats.clip_count} <span class="muted">clips</span></p>
        <p class="muted">{formatBytes(stats.total_bytes)} total</p>
        <button class="btn" onclick={() => (app.page = "clips")}>Open clips</button>
      {:else if !error}
        <p class="faint">Loading…</p>
      {/if}
    </section>
{/snippet}

<div class="grid">
  {#each sections as id (id)}
    {#if id === "capture"}{@render capture()}
    {:else if id === "recent"}{@render recent_()}
    {:else if id === "storage"}{@render storage_()}
    {:else}{@render library()}{/if}
  {/each}
  {#if sections.length === 0}
    <p class="muted">All boxes on Home are hidden. Show them again in Settings → Layout.</p>
  {/if}
</div>


<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: var(--space-4);
  }
  .status {
    grid-column: 1 / -1;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  .between {
    justify-content: space-between;
  }
  .big {
    font-size: calc(26px * var(--text-scale));
    font-weight: 600;
    letter-spacing: -0.02em;
  }
  .big span {
    font-size: var(--fs-m);
    font-weight: normal;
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
  }
  .path {
    word-break: break-all;
  }
  .bad {
    color: var(--warning);
  }
  .dot.rec {
    background: var(--danger);
  }
  .recent {
    grid-column: 1 / -1;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  /* One row: clips that do not fit are cut off instead of starting a second row. */
  .recent-row {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    grid-template-rows: auto;
    grid-auto-rows: 0;
    column-gap: var(--space-4);
    row-gap: 0;
    overflow: hidden;
  }
  .card .btn {
    align-self: flex-start;
  }
</style>
