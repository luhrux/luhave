<script lang="ts">
  // Clip viewer: video with custom controls, lossless trimming and clip actions.
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount, tick } from "svelte";
  import { api, errorMessage, type Clip } from "./api";
  import { app } from "./state.svelte";
  import { formatBytes, formatDate, formatTimecode } from "./format";
  import Icon from "./Icon.svelte";
  import SharePanel from "./SharePanel.svelte";

  let { clipId, onclose, onopen }: { clipId: number; onclose: () => void; onopen: (id: number) => void } = $props();

  const SPEEDS = [0.25, 0.5, 1, 1.5, 2];
  const MIN_TRIM = 0.1;

  let clip = $state<Clip | null>(null);
  let src = $state<string | null>(null);
  let problem = $state<string | null>(null);
  let actionError = $state<string | null>(null);

  let video = $state<HTMLVideoElement>();
  let bar = $state<HTMLElement>();
  let paused = $state(true);
  let time = $state(0);
  let duration = $state(0);
  let volume = $state(1);
  let muted = $state(false);
  let speed = $state(1);
  let fullscreen = $state(false);

  let trimming = $state(false);
  let trimStart = $state(0);
  let trimEnd = $state(0);
  let savingTrim = $state(false);
  let trimmed = $state<Clip | null>(null);

  let renaming = $state(false);
  let newTitle = $state("");
  let titleInput = $state<HTMLInputElement>();
  let confirmDelete = $state(false);
  let deleting = $state(false);
  let sharing = $state(false);
  let canShare = $state(false);
  void api.shareSupported().then((v) => (canShare = v), () => (canShare = false));

  const pct = (t: number) => (duration > 0 ? Math.min(100, Math.max(0, (t / duration) * 100)) : 0);
  const frame = $derived(clip?.fps ? 1 / clip.fps : 1 / 60);

  $effect(() => {
    void open(clipId);
  });

  async function open(id: number) {
    clip = null;
    src = null;
    problem = null;
    actionError = null;
    trimming = false;
    trimmed = null;
    renaming = false;
    confirmDelete = false;
    sharing = false;
    time = 0;
    duration = 0;
    try {
      const o = await api.openClip(id);
      if (id !== clipId) return;
      clip = o.clip;
      duration = o.clip.duration_ms / 1000;
      // The query makes the address unique per clip: a new file can reuse a deleted one's name,
      // and the web view must not mix in cached data of the old one.
      if (o.file_exists) src = `${o.url ?? convertFileSrc(o.clip.path)}?clip=${o.clip.id}-${o.clip.created_at_ms}`;
      else problem = `The file is missing. It was moved or deleted outside Luhave: ${o.clip.path}`;
    } catch (e) {
      problem = errorMessage(e);
    }
  }

  // Smooth playhead while playing (timeupdate alone fires only ~4 times a second).
  $effect(() => {
    if (paused) return;
    let raf = requestAnimationFrame(function step() {
      if (video) {
        time = video.currentTime;
        // While trimming, playback previews the selection.
        if (trimming && time >= trimEnd) {
          video.pause();
          time = trimEnd;
        }
      }
      raf = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(raf);
  });

  function onloaded() {
    if (!video) return;
    if (Number.isFinite(video.duration)) duration = video.duration;
    video.volume = volume;
    video.muted = muted;
    video.playbackRate = speed;
    void video.play().catch(() => {});
  }

  function onvideoerror() {
    const codec = clip?.video_codec;
    problem =
      codec && codec !== "h264"
        ? `This clip (${codec.toUpperCase()}) can't be played here. ${app.linux ? "The system has no decoder for it." : "HEVC and AV1 need Windows' codec extensions."} Use "Show in folder" to open it in another player.`
        : 'The clip could not be played. The file may be damaged. Use "Show in folder" to try another player.';
  }

  function seek(t: number) {
    if (!video) return;
    const c = Math.min(Math.max(0, t), duration);
    video.currentTime = c;
    time = c;
  }

  function toggle() {
    if (!video) return;
    if (!video.paused) return video.pause();
    if (trimming && (time < trimStart || time >= trimEnd - 0.02)) seek(trimStart);
    void video.play().catch(() => {});
  }

  function stepFrame(dir: 1 | -1) {
    video?.pause();
    seek(time + dir * frame);
  }

  // ---- timeline dragging (playhead and trim handles) ----
  type Grip = "head" | "start" | "end";
  let grip: Grip | null = null;

  function moveGrip(e: PointerEvent) {
    if (!grip || !bar) return;
    const r = bar.getBoundingClientRect();
    const t = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) * duration;
    if (grip === "start") trimStart = Math.min(t, trimEnd - MIN_TRIM);
    else if (grip === "end") trimEnd = Math.max(t, trimStart + MIN_TRIM);
    seek(grip === "start" ? trimStart : grip === "end" ? trimEnd : t);
  }

  function grab(e: PointerEvent, g: Grip) {
    if (e.button !== 0 || !bar || duration <= 0) return;
    e.preventDefault();
    e.stopPropagation();
    grip = g;
    bar.setPointerCapture(e.pointerId);
    if (g !== "head") video?.pause();
    moveGrip(e);
  }

  function handleKey(e: KeyboardEvent, which: "start" | "end") {
    const d = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
    if (!d) return;
    e.preventDefault();
    e.stopPropagation();
    const by = d * (e.shiftKey ? 1 : frame);
    if (which === "start") seek((trimStart = Math.min(Math.max(0, trimStart + by), trimEnd - MIN_TRIM)));
    else seek((trimEnd = Math.max(Math.min(duration, trimEnd + by), trimStart + MIN_TRIM)));
  }

  function startTrim() {
    trimming = true;
    trimmed = null;
    trimStart = 0;
    trimEnd = duration;
  }

  async function saveTrim() {
    if (!clip || savingTrim) return;
    savingTrim = true;
    actionError = null;
    try {
      trimmed = await api.trimClip(clip.id, Math.round(trimStart * 1000), Math.round(trimEnd * 1000));
      trimming = false;
    } catch (e) {
      actionError = errorMessage(e);
    } finally {
      savingTrim = false;
    }
  }

  // ---- clip actions ----
  async function act(f: () => Promise<Clip | void>) {
    actionError = null;
    try {
      const c = await f();
      if (c) clip = c;
    } catch (e) {
      actionError = errorMessage(e);
    }
  }

  async function beginRename() {
    if (!clip) return;
    newTitle = clip.title;
    renaming = true;
    await tick();
    titleInput?.select();
  }

  async function commitRename() {
    if (!clip || !renaming) return;
    renaming = false;
    const title = newTitle.trim();
    const id = clip.id;
    if (title && title !== clip.title) await act(() => api.renameClip(id, title));
  }

  async function remove() {
    if (!clip || deleting) return;
    const id = clip.id;
    deleting = true;
    actionError = null;
    // Release the file first: Windows can't recycle a file that is being read.
    const previous = src;
    src = null;
    await tick();
    try {
      await api.deleteClip(id);
      onclose();
    } catch (e) {
      actionError = errorMessage(e);
      src = previous;
    } finally {
      deleting = false;
      confirmDelete = false;
    }
  }

  // The app window itself goes fullscreen (the web view does not grant element fullscreen).
  async function setFullscreen(on: boolean) {
    if (on === fullscreen) return;
    fullscreen = on;
    try {
      await getCurrentWindow().setFullscreen(on);
    } catch (e) {
      fullscreen = false;
      actionError = errorMessage(e);
    }
  }
  const toggleFullscreen = () => setFullscreen(!fullscreen);

  function onkeydown(e: KeyboardEvent) {
    const el = e.target as HTMLElement;
    if (el.matches("input:not([type=range]), select, textarea") || e.ctrlKey || e.altKey || e.metaKey) return;
    // Space/Enter on a focused button must press that button.
    if (el.matches("button") && (e.key === " " || e.key === "Enter")) return;
    const actions: Record<string, () => void> = {
      " ": toggle,
      k: toggle,
      ArrowLeft: () => seek(time - 5),
      ArrowRight: () => seek(time + 5),
      ",": () => stepFrame(-1),
      ".": () => stepFrame(1),
      m: () => (muted = !muted),
      f: () => void toggleFullscreen(),
      Escape: () => {
        if (fullscreen) void setFullscreen(false);
        else if (confirmDelete) confirmDelete = false;
        else if (sharing) sharing = false;
        else if (trimming) trimming = false;
        else onclose();
      },
    };
    if (el.matches("input[type=range]") && e.key.startsWith("Arrow")) return;
    const a = actions[e.key];
    if (a) {
      e.preventDefault();
      a();
    }
  }

  // Leaving the player must never leave the window stuck in fullscreen.
  onMount(() => () => void setFullscreen(false));
</script>

<svelte:window {onkeydown} />

<header>
  <button class="btn" onclick={onclose}><Icon name="collapse" /> Clips</button>
  {#if clip}
    {#if renaming}
      <input
        class="input title-input"
        bind:this={titleInput}
        bind:value={newTitle}
        aria-label="Clip title"
        onblur={commitRename}
        onkeydown={(e) => {
          if (e.key === "Enter") void commitRename();
          if (e.key === "Escape") renaming = false;
        }}
      />
    {:else}
      <h1 title={clip.title}>{clip.title}</h1>
    {/if}
    <div class="row actions">
      <button class="btn" class:on={clip.favorite} aria-pressed={clip.favorite} onclick={() => act(() => api.setClipFavorite(clip!.id, !clip!.favorite))}>
        <Icon name="star" /> Favorite
      </button>
      {#if canShare}<button class="btn" class:on-share={sharing} onclick={() => (sharing = !sharing)}>Share link</button>{/if}
      <button class="btn" onclick={beginRename}>Rename</button>
      <button class="btn" onclick={() => act(() => api.revealClip(clip!.id))}>Show in folder</button>
      <button class="btn danger" onclick={() => (confirmDelete = true)}>Delete</button>
    </div>
  {/if}
</header>

{#if confirmDelete && clip}
  <div class="notice warn confirm" role="alertdialog" aria-label="Delete clip">
    <span class="grow">Move “{clip.title}” to the Recycle Bin?</span>
    <button class="btn" onclick={() => (confirmDelete = false)}>Cancel</button>
    <button class="btn danger" disabled={deleting} onclick={remove}>{deleting ? "Deleting…" : "Move to Recycle Bin"}</button>
  </div>
{/if}
{#if sharing && clip}
  <SharePanel
    {clip}
    onclose={() => (sharing = false)}
    ontrim={() => {
      sharing = false;
      startTrim();
    }}
  />
{/if}
{#if actionError}<p class="field-error selectable msg">{actionError}</p>{/if}
{#if trimmed}
  <div class="notice confirm">
    <span class="grow">Saved “{trimmed.title}” ({formatTimecode(trimmed.duration_ms / 1000)}). The original is unchanged.</span>
    <button class="btn" onclick={() => trimmed && onopen(trimmed.id)}>Open it</button>
  </div>
{/if}

<section class="stage" class:fullscreen>
  <div class="screen" class:trimming>
    {#if problem}
      <p class="problem selectable">{problem}</p>
    {:else if src}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        bind:this={video}
        {src}
        bind:paused
        bind:volume
        bind:muted
        onloadedmetadata={onloaded}
        onseeked={() => video && (time = video.currentTime)}
        onerror={onvideoerror}
        onclick={toggle}
        ondblclick={toggleFullscreen}
      ></video>
    {/if}
  </div>

  {#if src && !problem}
    <div class="controls">
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="timeline" onpointerdown={(e) => grab(e, "head")}>
        <div
          class="bar"
          bind:this={bar}
          onpointermove={moveGrip}
          onpointerup={() => (grip = null)}
          onpointercancel={() => (grip = null)}
        >
          {#if trimming}
            <div class="range" style="left: {pct(trimStart)}%; right: {100 - pct(trimEnd)}%"></div>
          {:else}
            <div class="played" style="width: {pct(time)}%"></div>
          {/if}
          <div class="head" style="left: {pct(time)}%"></div>
          {#if trimming}
            {#each [["start", trimStart, "Start"], ["end", trimEnd, "End"]] as const as [which, at, label] (which)}
              <div
                class="handle {which}"
                style="left: {pct(at)}%"
                role="slider"
                tabindex="0"
                aria-label="Trim {label.toLowerCase()}"
                aria-valuemin={0}
                aria-valuemax={duration}
                aria-valuenow={at}
                aria-valuetext={formatTimecode(at)}
                onpointerdown={(e) => grab(e, which)}
                onkeydown={(e) => handleKey(e, which)}
              ></div>
            {/each}
          {/if}
        </div>
      </div>

      <div class="row buttons">
        <button class="btn icon" onclick={toggle} aria-label={paused ? "Play" : "Pause"} title={paused ? "Play (Space)" : "Pause (Space)"}>
          <Icon name={paused ? "play" : "pause"} />
        </button>
        <span class="mono time">{formatTimecode(time)} / {formatTimecode(duration)}</span>
        <button class="btn icon" onclick={() => (muted = !muted)} aria-label={muted ? "Unmute" : "Mute"} title="Mute (M)">
          <Icon name={muted || volume === 0 ? "muted" : "volume"} />
        </button>
        <input type="range" min="0" max="1" step="0.02" bind:value={volume} aria-label="Volume" class="vol" />
        <span class="grow"></span>
        {#if !trimming && !fullscreen}<button class="btn" onclick={startTrim}><Icon name="trim" /> Trim</button>{/if}
        <select class="input" bind:value={speed} onchange={() => video && (video.playbackRate = speed)} aria-label="Playback speed">
          {#each SPEEDS as v (v)}<option value={v}>{v}×</option>{/each}
        </select>
        <button class="btn icon" onclick={toggleFullscreen} aria-label={fullscreen ? "Exit fullscreen" : "Fullscreen"} title="Fullscreen (F)">
          <Icon name="fullscreen" />
        </button>
      </div>

      {#if trimming}
        <div class="row trimbar">
          <button class="btn" onclick={() => (trimStart = Math.min(time, trimEnd - MIN_TRIM))}>Start here</button>
          <button class="btn" onclick={() => (trimEnd = Math.max(time, trimStart + MIN_TRIM))}>End here</button>
          <span class="mono">{formatTimecode(trimStart)} – {formatTimecode(trimEnd)} ({formatTimecode(trimEnd - trimStart)})</span>
          <span class="grow"></span>
          <button class="btn" onclick={() => (trimming = false)}>Cancel</button>
          <button class="btn primary" disabled={savingTrim} onclick={saveTrim}>{savingTrim ? "Saving…" : "Save as new clip"}</button>
        </div>
        <p class="faint small">
          No quality is lost: the video is copied, not re-encoded. The new clip can therefore start up to a couple of
          seconds earlier than chosen, at the previous keyframe.
        </p>
      {/if}
    </div>
  {/if}
</section>

{#if clip}
  <p class="faint small details selectable">
    {clip.game_name ?? "Unknown game"} · {formatDate(clip.created_at_ms)} · {clip.width}×{clip.height}
    {clip.fps ? `${Math.round(clip.fps)} FPS` : ""} · {clip.video_codec?.toUpperCase() ?? "?"}
    {clip.encoder ? `(${clip.encoder})` : ""} · {clip.audio_tracks} audio track{clip.audio_tracks === 1 ? "" : "s"} · {formatBytes(clip.size_bytes)}
  </p>
{/if}

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
    margin-bottom: var(--space-3);
  }
  h1,
  .title-input {
    flex: 1 1 200px;
    min-width: 0;
    font-size: var(--fs-l);
  }
  h1 {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .actions {
    gap: var(--space-2);
  }
  .btn.on-share {
    border-color: var(--accent);
  }
  .btn.on {
    color: var(--warning);
  }
  .btn.danger {
    color: var(--danger);
  }
  .btn.icon {
    width: var(--control-h);
    padding: 0;
    justify-content: center;
  }
  .confirm {
    align-items: center;
    margin-bottom: var(--space-3);
  }
  .grow {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .msg {
    margin-bottom: var(--space-3);
  }
  .stage {
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    overflow: hidden;
  }
  .screen {
    background: #000;
    display: grid;
    place-items: center;
    aspect-ratio: 16 / 9;
    max-height: calc(100vh - 270px);
    min-height: 200px;
  }
  .screen.trimming {
    max-height: calc(100vh - 340px);
  }
  .stage.fullscreen {
    position: fixed;
    inset: 0;
    z-index: 100;
    border: 0;
    border-radius: 0;
  }
  .stage.fullscreen .screen {
    flex: 1;
    max-height: none;
    aspect-ratio: auto;
    min-height: 0;
  }
  video {
    width: 100%;
    height: 100%;
    min-height: 0;
    object-fit: contain;
  }
  .problem {
    max-width: 520px;
    padding: var(--space-5);
    color: #c9ced6;
    text-align: center;
    overflow-wrap: anywhere;
  }
  .controls {
    padding: var(--space-2) var(--space-4) var(--space-3);
  }
  .timeline {
    padding: 12px 0;
    cursor: pointer;
    touch-action: none;
  }
  .bar {
    position: relative;
    height: 6px;
    border-radius: 3px;
    background: var(--surface-3);
  }
  .played,
  .range {
    position: absolute;
    top: 0;
    bottom: 0;
    background: var(--accent);
    border-radius: 3px;
  }
  .played {
    left: 0;
  }
  .head {
    position: absolute;
    top: -4px;
    width: 4px;
    height: 14px;
    margin-left: -2px;
    border-radius: 2px;
    background: var(--text);
    pointer-events: none;
  }
  .handle {
    position: absolute;
    top: -9px;
    width: 12px;
    height: 24px;
    background: var(--accent);
    border: 2px solid var(--surface);
    cursor: ew-resize;
  }
  .handle.start {
    margin-left: -12px;
    border-radius: 5px 0 0 5px;
  }
  .handle.end {
    border-radius: 0 5px 5px 0;
  }
  .handle:focus-visible {
    outline: 2px solid var(--text);
  }
  .buttons,
  .trimbar {
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  .trimbar {
    margin-top: var(--space-3);
  }
  .time {
    padding: 0 var(--space-2);
  }
  .vol {
    width: 90px;
  }
  .small {
    font-size: var(--fs-s);
  }
  .trimbar + .small {
    margin-top: var(--space-2);
  }
  .details {
    margin-top: var(--space-3);
  }
</style>
