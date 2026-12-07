<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, errorMessage, type Hotkeys, type Settings } from "../lib/api";
  import { support } from "../lib/support.svelte";
  import { app } from "../lib/state.svelte";
  import PageHeader from "../lib/PageHeader.svelte";
  import HotkeyInput from "../lib/HotkeyInput.svelte";
  import OverlaySettings from "../lib/OverlaySettings.svelte";
  import EncoderTable from "../lib/EncoderTable.svelte";
  import { formatSeconds } from "../lib/format";
  import { hotkeys } from "../lib/hotkeys.svelte";
  import UpdateInfo from "../lib/UpdateInfo.svelte";
  import SharedLinks from "../lib/SharedLinks.svelte";
  import ThemeEditor from "../lib/ThemeEditor.svelte";
  import LayoutEditor from "../lib/LayoutEditor.svelte";
  import { updates } from "../lib/updates.svelte";

  const s = $derived(app.settings as Settings);
  const paths = $derived(app.boot?.paths);
  let actionError = $state<string | null>(null);
  let canShare = $state(false);
  void api.shareSupported().then((v) => (canShare = v), () => (canShare = false));

  const ACCENTS = ["#4f8cff", "#7c5cff", "#22c3a6", "#3ecf5b", "#f0b341", "#ff7a45", "#ff4d6d", "#e8eaed"];

  const HOTKEY_LABELS: { key: keyof Hotkeys; label: string }[] = $derived([
    { key: "save_replay", label: "Save instant replay" },
    { key: "save_short_replay", label: `Save a short clip (last ${formatSeconds(s.replay.short_secs)})` },
    { key: "toggle_recording", label: "Start / stop recording" },
    { key: "pause_recording", label: "Pause / resume recording" },
    { key: "take_screenshot", label: "Take screenshot" },
    { key: "toggle_mic_mute", label: "Mute / unmute microphone" },
    { key: "open_app", label: "Open Luhave" },
    ...(app.linux ? [] : [{ key: "toggle_overlay" as const, label: "Show / hide the overlay" }]),
  ]);
  /** The desktop decides about the keys (Linux). */
  const byDesktop = $derived(hotkeys.state.manager === "desktop");
  const declined = $derived(byDesktop && hotkeys.state.list.some((h) => h.state === "failed"));
  let hotkeyError = $state<string | null>(null);

  let tray = $state(true);
  $effect(() => {
    if (app.linux) api.trayVisible().then((v) => (tray = v), () => {});
  });

  async function configureHotkeys() {
    hotkeyError = null;
    try {
      await api.configureHotkeys();
    } catch (e) {
      hotkeyError = errorMessage(e);
    }
  }
  const DEFAULT_HOTKEYS: Hotkeys = {
    save_replay: "Alt+F10",
    save_short_replay: "Alt+Shift+F10",
    toggle_recording: "Alt+F9",
    pause_recording: "Alt+Shift+F9",
    take_screenshot: "Alt+F11",
    toggle_mic_mute: "Alt+F7",
    open_app: "Alt+F6",
    toggle_overlay: null,
  };

  const save = () => app.scheduleSave();

  async function pickFolder(which: "clips_dir" | "screenshots_dir") {
    try {
      const dir = await open({ directory: true, multiple: false, defaultPath: s.storage[which] ?? undefined });
      if (typeof dir === "string") {
        s.storage[which] = dir;
        save();
      }
    } catch (e) {
      actionError = errorMessage(e);
    }
  }

  async function openFolder(kind: "logs" | "data" | "clips" | "screenshots") {
    try {
      await api.openFolder(kind);
      actionError = null;
    } catch (e) {
      actionError = errorMessage(e);
    }
  }
</script>

<PageHeader title="Settings" />

<div class="stack">
  {#if actionError}<p class="field-error">{actionError}</p>{/if}

  <section class="card">
    <h2>Appearance</h2>
    <div class="setting">
      <div class="label"><span>Theme</span></div>
      <div class="segmented">
        {#each [["dark", "Dark"], ["light", "Light"], ["system", "System"]] as [v, l] (v)}
          <button class:active={s.appearance.theme === v} onclick={() => ((s.appearance.theme = v as Settings["appearance"]["theme"]), save())}>{l}</button>
        {/each}
      </div>
    </div>
    <div class="setting">
      <div class="label"><span>Accent colour</span></div>
      <div class="row">
        {#each ACCENTS as c (c)}
          <button
            class="swatch"
            class:active={s.appearance.accent.toLowerCase() === c}
            style="background: {c}"
            aria-label="Accent {c}"
            onclick={() => ((s.appearance.accent = c), save())}
          ></button>
        {/each}
        <input type="color" class="picker" bind:value={s.appearance.accent} oninput={save} aria-label="Custom accent colour" />
      </div>
    </div>
    <div class="setting">
      <div class="label"><span>Density</span><span class="hint">Compact fits more on screen.</span></div>
      <div class="segmented">
        {#each [["comfortable", "Comfortable"], ["compact", "Compact"]] as [v, l] (v)}
          <button class:active={s.appearance.density === v} onclick={() => ((s.appearance.density = v as Settings["appearance"]["density"]), save())}>{l}</button>
        {/each}
      </div>
    </div>
    <div class="setting">
      <div class="label"><span>Sidebar</span></div>
      <div class="segmented">
        {#each [["expanded", "Icons and labels"], ["collapsed", "Icons only"]] as [v, l] (v)}
          <button class:active={s.appearance.sidebar === v} onclick={() => ((s.appearance.sidebar = v as Settings["appearance"]["sidebar"]), save())}>{l}</button>
        {/each}
      </div>
    </div>
    <div class="setting">
      <div class="label"><span>Clip thumbnail size</span></div>
      <div class="segmented">
        {#each [["small", "Small"], ["medium", "Medium"], ["large", "Large"]] as [v, l] (v)}
          <button class:active={s.appearance.clip_grid_size === v} onclick={() => ((s.appearance.clip_grid_size = v as Settings["appearance"]["clip_grid_size"]), save())}>{l}</button>
        {/each}
      </div>
    </div>
    <div class="setting">
      <div class="label"><span>Reduce motion</span><span class="hint">Turns off interface animations.</span></div>
      <input type="checkbox" class="switch" bind:checked={s.appearance.reduce_motion} onchange={save} />
    </div>
    {#if app.boot?.support_page}
      <div class="setting">
        <div class="label"><span>Support button</span><span class="hint">Shows “Help me buy a fursuit 🦊” in the sidebar.</span></div>
        <input type="checkbox" class="switch" aria-label="Support button" bind:checked={s.appearance.support_button} onchange={save} />
      </div>
    {/if}
  </section>

  <ThemeEditor />
  <LayoutEditor />

  <section class="card">
    <h2>Storage</h2>
    {#each [["clips_dir", "Clips and recordings", paths?.default_clips_dir, "clips"], ["screenshots_dir", "Screenshots", paths?.default_screenshots_dir, "screenshots"]] as const as [key, label, def, kind] (key)}
      <div class="setting">
        <div class="label">
          <span>{label}</span>
          <span class="hint mono selectable">{s.storage[key] ?? def}{s.storage[key] ? "" : " (default)"}</span>
        </div>
        <div class="row">
          <button class="btn" onclick={() => openFolder(kind)}>Open</button>
          <button class="btn" onclick={() => pickFolder(key)}>Change…</button>
          {#if s.storage[key]}<button class="btn" onclick={() => ((s.storage[key] = null), save())}>Use default</button>{/if}
        </div>
      </div>
    {/each}
  </section>

  <section class="card">
    <h2>Hotkeys</h2>
    <p class="hint faint">
      {#if byDesktop}
        Your desktop manages these shortcuts and asks you once whether Luhave may use them. They work system-wide, also
        while a game has focus. Change them in your desktop's settings for shortcuts.
      {:else}
        {#if hotkeys.state.manager !== "xwayland"}Shortcuts work system-wide, also while a game has focus.{/if}
        If another program already uses a
        combination, it is shown here. Choose a different one.
      {/if}
    </p>
    {#if hotkeys.state.manager === "xwayland"}
      <p class="hint warn-text">
        Your desktop does not let programs set shortcuts for the whole system.
        {#if hotkeys.state.list.some((h) => h.state === "active")}These work only while a program that runs through Xwayland has the keyboard. Most games do, the desktop itself does not.{/if}
      </p>
      <p class="hint faint">
        For shortcuts that always work, add them in your desktop's keyboard settings with commands like these:
        <span class="mono selectable commands">"{hotkeys.state.command}" save-replay<br />"{hotkeys.state.command}" toggle-recording<br />"{hotkeys.state.command}" take-screenshot</span>
        Also: save-short-replay, pause-recording, toggle-mic-mute, open-app. Do not use the same keys in both places.
      </p>
    {/if}
    {#if hotkeyError}<p class="field-error selectable">{hotkeyError}</p>{/if}
    {#each HOTKEY_LABELS as h (h.key)}
      {@const st = hotkeys.of(h.key)}
      <div class="setting">
        <div class="label">
          <span>
            {h.label}
            {#if st?.state === "active"}<span class="badge"><span class="dot ok"></span>Active</span>
            {:else if st?.state === "in_use"}<span class="badge warnb">Used by another app</span>
            {:else if st?.state === "asking"}<span class="badge">Your desktop is asking you</span>
            {:else if st?.state === "failed"}<span class="badge warnb">Not registered</span>{/if}
          </span>
          {#if app.issueFor(`hotkeys.${h.key}`)}<span class="field-error">{app.issueFor(`hotkeys.${h.key}`)}</span>
          {:else if st?.message && (st.state === "in_use" || st.state === "failed")}<span class="field-error">{st.message}</span>
          {:else if st?.message}<span class="hint">{st.message}</span>{/if}
        </div>
        {#if byDesktop}<span class="mono">{st?.state === "active" ? st.binding : "—"}</span>
        {:else}<HotkeyInput value={s.hotkeys[h.key]} invalid={!!app.issueFor(`hotkeys.${h.key}`)} onchange={(v) => ((s.hotkeys[h.key] = v), save())} />{/if}
      </div>
    {/each}
    <div class="setting">
      <div class="label"><span>Play a sound when a shortcut action succeeds or fails</span><span class="hint">Useful in fullscreen games, where Luhave is not visible.</span></div>
      <input type="checkbox" class="switch" bind:checked={s.general.hotkey_sound} onchange={save} />
    </div>
    <div class="row" style="justify-content: flex-end; margin-top: var(--space-2)">
      {#if declined}<button class="btn" onclick={configureHotkeys}>Ask again</button>
      {:else if byDesktop && hotkeys.state.desktop_settings}<button class="btn" onclick={configureHotkeys}>Change in the desktop's settings</button>
      {:else if !byDesktop}<button class="btn" onclick={() => ((s.hotkeys = { ...DEFAULT_HOTKEYS }), save())}>Reset to defaults</button>{/if}
    </div>
  </section>

  <section class="card">
    <h2>Overlay</h2>
    <OverlaySettings />
  </section>

  <section class="card">
    <h2>Screenshots</h2>
    <div class="setting">
      <div class="label"><span>Format</span><span class="hint">PNG is lossless; JPEG files are much smaller.</span></div>
      <div class="segmented">
        <button class:active={s.screenshots.format === "png"} onclick={() => ((s.screenshots.format = "png"), save())}>PNG</button>
        <button class:active={s.screenshots.format === "jpeg"} onclick={() => ((s.screenshots.format = "jpeg"), save())}>JPEG</button>
      </div>
    </div>
    {#if s.screenshots.format === "jpeg"}
      <div class="setting">
        <div class="label"><span>JPEG quality</span></div>
        <div class="row">
          <input type="range" min="1" max="100" bind:value={s.screenshots.jpeg_quality} oninput={save} />
          <span class="mono">{s.screenshots.jpeg_quality}</span>
        </div>
      </div>
    {/if}
  </section>

  <section class="card">
    <h2>General</h2>
    <div class="setting">
      <div class="label">
        <span>Keep running {tray ? "in the tray " : ""}when the window is closed</span>
        <span class="hint">Closing the window frees its memory; recording continues in the background.
          {#if !tray}Your desktop shows no tray icons (GNOME needs an extension for them), so start Luhave again to get the window back.{/if}</span>
      </div>
      <input type="checkbox" class="switch" bind:checked={s.general.close_to_tray} onchange={save} />
    </div>
    <div class="setting">
      <div class="label"><span>{tray ? "Start minimized to tray" : "Start without a window"}</span></div>
      <input type="checkbox" class="switch" bind:checked={s.general.start_minimized} onchange={save} />
    </div>
    {#if app.boot?.appimage}
      <div class="setting">
        <div class="label"><span>Show Luhave in the applications menu</span><span class="hint">The entry follows this file when you move it and start it again. Some desktops, such as GNOME, allow shortcuts only with it.</span></div>
        <input type="checkbox" class="switch" bind:checked={s.general.menu_entry} onchange={save} />
      </div>
    {/if}
    {#if !tray}
      <div class="setting">
        <div class="label"><span>Quit</span><span class="hint">Ends Luhave completely. A recording is finished and saved first.</span></div>
        <button class="btn" onclick={() => api.quit()}>Quit Luhave</button>
      </div>
    {/if}
    <div class="setting">
      <div class="label"><span>Setup</span><span class="hint">Tests how fast this computer can record and suggests settings.</span></div>
      <button class="btn" onclick={() => (app.setupOpen = true)}>Run setup again</button>
    </div>
  </section>

  <section class="card">
    <h2>Encoders</h2>
    <EncoderTable />
  </section>

  {#if canShare}
    <section class="card">
      <h2>Shared links</h2>
      <SharedLinks />
    </section>
  {/if}

  <section class="card">
    <h2>Updates</h2>
    <div class="setting">
      <div class="label">
        <span>Look for updates</span>
        <span class="hint">
          {#if updates.state?.supported}Asks GitHub once a day for a newer version. GitHub sees your IP address, as when you visit its website. Nothing is installed before you click.
          {:else}This version cannot look for updates. New ones are on the download page.{/if}
        </span>
      </div>
      <input type="checkbox" class="switch" aria-label="Look for updates" disabled={!updates.state?.supported} bind:checked={s.general.check_updates} onchange={save} />
    </div>
    <UpdateInfo />
    {#if !updates.state?.supported}
      <div class="row"><button class="btn" onclick={updates.openPage}>Open download page</button></div>
      {#if updates.pageError}<p class="field-error selectable" role="alert">{updates.pageError}</p>{/if}
    {:else if !["available", "downloading", "installing"].includes(updates.state.phase)}
      <div class="row">
        <button class="btn" disabled={updates.state.phase === "checking"} onclick={() => api.checkUpdates()}>Look now</button>
        <span class="muted" role="status">{updates.state.phase === "checking" ? "Looking…" : updates.state.phase === "up_to_date" ? "You have the newest version." : ""}</span>
      </div>
      {#if updates.state.error}<p class="field-error selectable" role="alert">{updates.state.error}</p>{/if}
    {/if}
  </section>

  <section class="card">
    <h2>About</h2>
    <table class="plain selectable">
      <tbody>
        <tr><td class="muted">Version</td><td>{app.boot?.version}</td></tr>
        <tr><td class="muted">System</td><td>{app.boot?.os}</td></tr>
        <tr><td class="muted">Data folder</td><td class="mono">{paths?.data_dir}{paths?.portable ? " (portable)" : ""}</td></tr>
        <tr><td class="muted">Settings folder</td><td class="mono">{paths?.config_dir}</td></tr>
      </tbody>
    </table>
    <div class="row" style="margin-top: var(--space-3)">
      <button class="btn" onclick={() => openFolder("logs")}>Open logs folder</button>
      <button class="btn" onclick={() => openFolder("data")}>Open data folder</button>
    </div>
    <div class="row support">
      <button class="btn" onclick={support.open} disabled={!app.boot?.support_page}>Help me buy a fursuit 🦊</button>
      <span class="faint">
        {app.boot?.support_page ? "Entirely optional. Opens in your browser." : "No support page is set up in this version yet."}
      </span>
    </div>
    {#if support.error}<p class="field-error" role="alert">{support.error}</p>{/if}
  </section>
</div>

<style>
  .support {
    margin-top: var(--space-4);
    padding-top: var(--space-4);
    border-top: 1px solid var(--border);
  }
  .stack {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 860px;
  }
  .card h2 {
    margin-bottom: var(--space-2);
  }
  .swatch {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 2px solid transparent;
    cursor: pointer;
    padding: 0;
    outline: 1px solid var(--border);
  }
  .swatch.active {
    border-color: var(--bg);
    outline: 2px solid var(--text);
  }
  .picker {
    width: 30px;
    height: 26px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-s);
    background: none;
    cursor: pointer;
  }
  .warnb,
  .warn-text {
    color: var(--warning);
  }
  .commands {
    display: block;
    margin: var(--space-2) 0;
    overflow-wrap: anywhere;
  }
  .label .badge {
    margin-left: 6px;
  }
  .hint {
    overflow-wrap: anywhere;
  }
</style>
