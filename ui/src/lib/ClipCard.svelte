<script lang="ts">
  // One clip in a grid: picture, length, title, game, date and size.
  import { convertFileSrc } from "@tauri-apps/api/core";
  import type { Clip } from "./api";
  import { formatBytes, formatDate, formatDuration } from "./format";
  import Icon from "./Icon.svelte";

  let {
    clip,
    selected,
    onclick,
  }: {
    clip: Clip;
    /** undefined = not selecting; true/false = selecting and whether this one is picked. */
    selected?: boolean;
    onclick: (e: MouseEvent) => void;
  } = $props();
</script>

<button class="clip" class:selected aria-pressed={selected} {onclick}>
  <div class="thumb">
    {#if selected !== undefined}<span class="tick" class:on={selected}>{#if selected}<Icon name="check" size={14} />{/if}</span>{/if}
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

<style>
  .clip {
    border-radius: var(--radius-m);
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--border);
    padding: 0;
    text-align: left;
    cursor: pointer;
    transition: border-color var(--t-fast);
    /* A button centres its content; cards of different heights must still line up at the top. */
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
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
  .meta h3,
  .meta p {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta p {
    font-size: var(--fs-s);
  }
</style>
