<script lang="ts">
  import type { RecordingProfile, Settings } from "./api";
  import { app } from "./state.svelte";
  import { editor } from "./profiles.svelte";
  import { rcSummary, videoSummary } from "./format";
  import ProfileEditor from "./ProfileEditor.svelte";

  let { tracks }: { tracks: number } = $props();

  const s = $derived(app.settings as Settings);
  let confirmDelete = $state<string | null>(null);

  /** New profiles start from the one used for recordings. */
  function create() {
    const base = s.profiles.find((p) => p.id === s.recording.profile_id) ?? s.profiles[0];
    if (base) editor.copyOf(base, "New profile");
  }

  const usedBy = (p: RecordingProfile) => [
    ...(s.replay.profile_id === p.id ? ["Replay"] : []),
    ...(s.recording.profile_id === p.id ? ["Recording"] : []),
    ...s.games.rules.filter((r) => r.replay_profile_id === p.id || r.recording_profile_id === p.id).map((r) => r.name),
  ];
</script>

{#if editor.draft}
  <h2>{editor.original ? `Edit “${editor.original.name}”` : "New profile"}</h2>
  <ProfileEditor {tracks} />
{:else}
  <div class="head row">
    <div>
      <h2>Profiles</h2>
      <p class="hint faint">Named sets of video and audio settings. Choose above which one replays and recordings use.</p>
    </div>
    <div class="row">
      <button class="btn" onclick={() => editor.import()}>Import…</button>
      <button class="btn primary" onclick={create}>New profile</button>
    </div>
  </div>
  {#if editor.message}<p class={editor.message.error ? "field-error" : "hint muted"} role="status">{editor.message.text}</p>{/if}

  {#each s.profiles as p (p.id)}
    {@const used = usedBy(p)}
    <div class="setting">
      <div class="label">
        <span class="title">{p.name}{#each used as u (u)}<span class="badge">{u}</span>{/each}</span>
        <span class="hint">{videoSummary(p)} · {rcSummary(p)}</span>
      </div>
      {#if confirmDelete === p.id}
        <div class="row" role="alertdialog" aria-label="Delete profile">
          <span>Delete this profile?</span>
          <button class="btn" onclick={() => ((confirmDelete = null), editor.remove(p))}>Delete</button>
          <button class="btn" onclick={() => (confirmDelete = null)}>Keep</button>
        </div>
      {:else}
        <div class="row buttons">
          <button class="btn" onclick={() => editor.edit(p)}>Edit</button>
          <button class="btn" onclick={() => editor.copyOf(p, `${p.name} copy`)}>Duplicate</button>
          <button class="btn" onclick={() => editor.export(p)}>Export…</button>
          <button
            class="btn"
            disabled={used.length > 0}
            title={used.length ? `In use for ${used.join(" and ").toLowerCase()}. Choose another profile there first.` : ""}
            onclick={() => (confirmDelete = p.id)}>Delete</button
          >
        </div>
      {/if}
    </div>
  {/each}
{/if}

<style>
  h2 {
    margin-bottom: var(--space-2);
  }
  .head {
    justify-content: space-between;
    align-items: flex-start;
  }
  .hint {
    font-size: var(--fs-s);
  }
  .title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  .buttons {
    gap: var(--space-2);
    flex: none;
  }
</style>
