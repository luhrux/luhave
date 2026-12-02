<script lang="ts">
  import { api, errorMessage, type GameCandidate, type GameRule, type Settings } from "../lib/api";
  import { app } from "../lib/state.svelte";
  import { games } from "../lib/games.svelte";
  import PageHeader from "../lib/PageHeader.svelte";

  const s = $derived(app.settings as Settings);
  const st = $derived(games.state);

  let programs = $state<GameCandidate[] | null>(null);
  let message = $state<{ text: string; error: boolean } | null>(null);

  const ruleOf = (key: string) => s.games.rules.find((r) => r.key === key);
  const sources = { manual: "In your list", known: "Known game", library: "Found in a game library" };

  async function showPrograms() {
    message = null;
    try {
      programs = (await api.runningPrograms()).filter((c) => !ruleOf(c.key) && !st?.running.some((g) => g.executable === c.executable));
    } catch (e) {
      message = { text: errorMessage(e), error: true };
    }
  }

  function add(c: GameCandidate) {
    const rule = ruleOf(c.key);
    if (rule?.excluded) {
      rule.excluded = false;
      app.scheduleSave();
      message = { text: `${rule.name} is no longer ignored.`, error: false };
    } else {
      const added = games.add({ key: c.key, name: c.title });
      message = { text: added ? `${c.title} was added.` : `${c.executable} is already in the list.`, error: false };
    }
    programs = null;
  }

  async function browse() {
    message = null;
    try {
      const c = await api.pickGame();
      if (c) add(c);
    } catch (e) {
      message = { text: errorMessage(e), error: true };
    }
  }

  function remove(r: GameRule) {
    s.games.rules = s.games.rules.filter((x) => x.key !== r.key);
    app.scheduleSave();
  }

  function rename(r: GameRule, input: HTMLInputElement) {
    const name = input.value.trim();
    if (name) {
      r.name = name;
      app.scheduleSave();
    } else {
      input.value = r.name;
    }
  }
</script>

{#snippet profile(r: GameRule, field: "replay_profile_id" | "recording_profile_id", label: string, standard: string)}
  <label class="pick">
    <span class="faint">{label}</span>
    <select
      class="input"
      value={r[field] ?? ""}
      onchange={(e) => {
        r[field] = e.currentTarget.value || null;
        app.scheduleSave();
      }}
    >
      <option value="">Default ({s.profiles.find((p) => p.id === standard)?.name ?? "—"})</option>
      {#each s.profiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
    </select>
  </label>
{/snippet}

<PageHeader title="Games" subtitle="Clips are filed under the game you play" />

{#if st && !st.supported}
  <section class="card"><p class="muted">Game detection is not available on this system yet.</p></section>
{:else}
  <div class="stack">
    <section class="card">
      <h2>Detection</h2>
      <div class="setting">
        <div class="label">
          <span class="title">Detect games</span>
          <span class="hint">Reads only the names of open windows and programs. Luhave never touches a game's memory or files.</span>
        </div>
        <input type="checkbox" class="switch" aria-label="Detect games" bind:checked={s.games.enabled} onchange={() => app.scheduleSave()} />
      </div>
      <div class="setting">
        <div class="label">
          <span class="title">Instant replay only in games</span>
          <span class="hint">
            Starts the replay buffer when a game starts and stops it a few seconds after the game closes. What is in the buffer is then gone.
          </span>
        </div>
        <input
          type="checkbox"
          class="switch"
          aria-label="Instant replay only in games"
          disabled={!s.games.enabled}
          bind:checked={s.games.replay_only_in_games}
          onchange={() => app.scheduleSave()}
        />
      </div>
    </section>

    {#if s.games.enabled}
      <section class="card">
        <h2>Running now</h2>
        {#if st?.error}
          <p class="field-error">{st.error}</p>
        {:else if !st?.running.length}
          <p class="muted">No game is running. If yours is and is not listed here, add it below.</p>
        {:else}
          {#each st.running as g (g.key)}
            <div class="setting">
              <div class="label">
                <span class="title">{g.name}{#if g.key === st.current?.key}<span class="badge"><span class="dot ok"></span>Current game</span>{/if}</span>
                <span class="hint">{sources[g.source]} · {g.executable}</span>
              </div>
              {#if !ruleOf(g.key)}
                <div class="row">
                  <button class="btn" onclick={() => games.add(g)}>Customize</button>
                  <button class="btn" onclick={() => games.add(g, true)}>Ignore</button>
                </div>
              {/if}
            </div>
          {/each}
        {/if}
      </section>
    {/if}

    <section class="card">
      <div class="row head">
        <div>
          <h2>Your games</h2>
          <p class="hint faint">Most games are recognized by themselves. Add one here if it is not, or to give it its own recording profile.</p>
        </div>
        <div class="row">
          <button class="btn" onclick={showPrograms}>Add running program</button>
          <button class="btn" onclick={browse}>Choose file…</button>
        </div>
      </div>
      {#if message}<p class={message.error ? "field-error" : "hint muted"} role="status">{message.text}</p>{/if}

      {#if programs}
        <div class="programs">
          {#each programs as c (c.key)}
            <button class="program" onclick={() => add(c)}>
              <span class="ellipsis">{c.title}</span><span class="faint">{c.executable}</span>
            </button>
          {:else}
            <p class="muted">No other programs with a window are open.</p>
          {/each}
          <button class="btn" onclick={() => (programs = null)}>Cancel</button>
        </div>
      {/if}

      {#each s.games.rules as r (r.key)}
        <div class="setting rule">
          <div class="label">
            {#if r.excluded}
              <span class="title">{r.name}<span class="badge">Ignored</span></span>
            {:else}
              <input class="input" aria-label="Game name" maxlength="100" value={r.name} onchange={(e) => rename(r, e.currentTarget)} />
            {/if}
            <span class="hint mono">{r.key}</span>
          </div>
          <div class="row controls">
            {#if !r.excluded}
              {@render profile(r, "replay_profile_id", "Replay profile", s.replay.profile_id)}
              {@render profile(r, "recording_profile_id", "Recording profile", s.recording.profile_id)}
            {/if}
            <button
              class="btn"
              onclick={() => {
                r.excluded = !r.excluded;
                app.scheduleSave();
              }}>{r.excluded ? "Stop ignoring" : "Ignore"}</button
            >
            <button class="btn" onclick={() => remove(r)}>Remove</button>
          </div>
        </div>
      {/each}
      {#if s.games.rules.length}
        <p class="hint faint">
          Switching to a game with its own replay profile restarts the replay buffer. Removing an entry brings back automatic detection.
        </p>
      {/if}
    </section>
  </div>
{/if}

<style>
  .stack {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 960px;
  }
  .card h2 {
    margin-bottom: var(--space-2);
  }
  .head {
    justify-content: space-between;
    align-items: flex-start;
    flex-wrap: wrap;
    gap: var(--space-3);
  }
  .badge {
    margin-left: var(--space-2);
  }
  .rule {
    flex-wrap: wrap;
  }
  .rule .label {
    min-width: 180px;
  }
  .controls {
    align-items: flex-end;
    flex-wrap: wrap;
  }
  .pick {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .pick select {
    max-width: 190px;
  }
  .programs {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    margin: var(--space-3) 0;
  }
  .program {
    display: flex;
    justify-content: space-between;
    gap: var(--space-4);
    width: 100%;
    padding: var(--space-2) var(--space-3);
    border: 0;
    border-radius: var(--radius-s);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .program:hover,
  .program:focus-visible {
    background: var(--surface-2);
  }
  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
