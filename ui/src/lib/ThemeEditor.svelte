<script lang="ts">
  // Settings → Customize look: own colours, font, text size, corners, and theme files.
  import { onMount } from "svelte";
  import { api, errorMessage, type ColorKey, type Corners, type Settings } from "./api";
  import { app } from "./state.svelte";
  import { COLOR_LABELS, contrast, effectiveColors, fontChoices, THEME_COLORS } from "./theme";

  const s = $derived(app.settings as Settings);
  const a = $derived(s.appearance);
  const save = () => app.scheduleSave();

  let systemDark = $state(true);
  onMount(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    systemDark = mq.matches;
    const on = (e: MediaQueryListEvent) => (systemDark = e.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  });

  const dark = $derived(a.theme === "system" ? systemDark : a.theme === "dark");
  const own = $derived(dark ? a.colors_dark : a.colors_light);
  const colors = $derived(effectiveColors(own, dark));
  const changed = $derived(Object.values(own).some((v) => v));
  const hardToRead = $derived(contrast(colors.text, colors.background) < 4.5 || contrast(colors.text, colors.panel) < 4.5);
  const keys = Object.keys(COLOR_LABELS) as ColorKey[];

  function setColor(k: ColorKey, v: string | null) {
    own[k] = v && v.toLowerCase() !== THEME_COLORS[dark ? "dark" : "light"][k] ? v : null;
    save();
  }
  function resetColors() {
    for (const k of keys) own[k] = null;
    save();
  }

  // Font: one of the system's fonts, or any installed font by name.
  const fonts = $derived(fontChoices(app.linux));
  let otherFont = $state(false);
  let fontText = $state("");
  let fontError = $state<string | null>(null);
  const FONT_OK = /^[\p{L}\p{N} ._-]{1,64}$/u;
  const fontSelect = $derived(a.font === null ? "" : otherFont || !fonts.includes(a.font) ? "other" : a.font);

  function pickFont(v: string) {
    fontError = null;
    if (v === "other") {
      otherFont = true;
      fontText = a.font ?? "";
      return;
    }
    otherFont = false;
    a.font = v || null;
    save();
  }
  function typeFont(v: string) {
    fontText = v;
    const name = v.trim();
    if (!name) {
      fontError = null;
      return;
    }
    if (!FONT_OK.test(name)) {
      fontError = "Use letters, digits, spaces, - _ and . only.";
      return;
    }
    fontError = null;
    a.font = name;
    save();
  }

  let message = $state<string | null>(null);
  let error = $state<string | null>(null);
  let confirmReset = $state(false);

  async function exportTheme() {
    message = error = null;
    try {
      const path = await api.exportTheme($state.snapshot(a));
      if (path) message = `Saved to ${path}`;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function importTheme() {
    message = error = null;
    try {
      const t = await api.importTheme();
      if (!t) return;
      a.accent = t.accent;
      a.density = t.density;
      a.colors_dark = t.colors_dark;
      a.colors_light = t.colors_light;
      a.font = t.font;
      a.text_scale = t.text_scale;
      a.corners = t.corners;
      otherFont = false;
      save();
      message = "Theme loaded. It replaced your colours, font, text size, corners, accent and density.";
    } catch (e) {
      error = errorMessage(e);
    }
  }

  function resetLook() {
    a.accent = "#4f8cff";
    a.density = "comfortable";
    for (const k of keys) {
      a.colors_dark[k] = null;
      a.colors_light[k] = null;
    }
    a.font = null;
    a.text_scale = 100;
    a.corners = "normal";
    otherFont = false;
    confirmReset = false;
    save();
    message = "The normal look is back.";
  }
</script>

<section class="card">
  <h2>Customize look</h2>
  <p class="muted intro">Changes show at once. None of them make Luhave slower.</p>

  <div class="setting">
    <div class="label"><span>Text size</span><span class="hint">{a.text_scale} %</span></div>
    <input
      type="range"
      min="80"
      max="130"
      step="5"
      value={a.text_scale}
      aria-label="Text size in percent"
      onchange={(e) => ((a.text_scale = Number(e.currentTarget.value)), save())}
    />
  </div>

  <div class="setting">
    <div class="label"><span>Font</span><span class="hint">A font that is not installed shows as the normal one.</span></div>
    <div class="font">
      <select class="input" value={fontSelect} onchange={(e) => pickFont(e.currentTarget.value)} aria-label="Font">
        <option value="">Normal</option>
        {#each fonts as f (f)}<option value={f} style="font-family: '{f}'">{f}</option>{/each}
        <option value="other">Other…</option>
      </select>
      {#if fontSelect === "other"}
        <input class="input" placeholder="Font name" value={fontText || a.font} oninput={(e) => typeFont(e.currentTarget.value)} aria-label="Font name" />
      {/if}
    </div>
  </div>
  {#if fontError}<p class="field-error">{fontError}</p>{/if}

  <div class="setting">
    <div class="label"><span>Corners</span></div>
    <div class="segmented">
      {#each [["square", "Square"], ["normal", "Normal"], ["round", "Round"]] as [v, l] (v)}
        <button class:active={a.corners === v} onclick={() => ((a.corners = v as Corners), save())}>{l}</button>
      {/each}
    </div>
  </div>

  <div class="setting colors-head">
    <div class="label">
      <span>Colours</span>
      <span class="hint">For the {dark ? "dark" : "light"} theme. The {dark ? "light" : "dark"} theme keeps its own.</span>
    </div>
    <button class="btn" disabled={!changed} onclick={resetColors}>Reset colours</button>
  </div>
  <div class="colors">
    {#each keys as k (k)}
      <label class="color">
        <input type="color" value={colors[k]} oninput={(e) => setColor(k, e.currentTarget.value)} />
        <span>{COLOR_LABELS[k]}</span>
        {#if own[k]}
          <button class="link" onclick={(e) => (e.preventDefault(), setColor(k, null))} aria-label="Reset {COLOR_LABELS[k]}">Reset</button>
        {/if}
      </label>
    {/each}
  </div>
  {#if hardToRead}<p class="warn-text">The text may be hard to read on these colours.</p>{/if}

  <div class="setting">
    <div class="label"><span>Theme file</span><span class="hint">Save your look to share it, or load one.</span></div>
    <div class="row">
      <button class="btn" onclick={exportTheme}>Export…</button>
      <button class="btn" onclick={importTheme}>Import…</button>
      <button class="btn" onclick={() => (confirmReset = true)}>Reset look</button>
    </div>
  </div>
  {#if confirmReset}
    <div class="notice warn confirm" role="alertdialog" aria-label="Reset look">
      <span class="grow">Go back to the normal colours, font, text size, corners, accent and density?</span>
      <button class="btn" onclick={() => (confirmReset = false)}>Cancel</button>
      <button class="btn danger" onclick={resetLook}>Reset</button>
    </div>
  {/if}
  {#if message}<p class="muted selectable">{message}</p>{/if}
  {#if error}<p class="field-error" role="alert">{error}</p>{/if}
</section>

<style>
  .intro {
    margin-bottom: var(--space-2);
  }
  .font {
    display: flex;
    gap: var(--space-2);
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  .font .input {
    min-width: 160px;
  }
  .colors-head {
    padding-bottom: var(--space-2);
  }
  .colors {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
    gap: var(--space-2) var(--space-4);
    padding-bottom: var(--space-3);
  }
  .color {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    cursor: pointer;
  }
  .color input {
    width: 30px;
    height: 26px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-s);
    background: none;
    cursor: pointer;
    flex: none;
  }
  .link {
    border: 0;
    background: none;
    color: var(--accent);
    cursor: pointer;
    padding: 0;
    font-size: var(--fs-s);
  }
  .warn-text {
    color: var(--warning);
    font-size: var(--fs-s);
    padding-bottom: var(--space-2);
  }
  .confirm {
    align-items: center;
    margin: var(--space-2) 0;
  }
  .grow {
    flex: 1;
  }
</style>
