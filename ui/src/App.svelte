<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorMessage } from "./lib/api";
  import { support } from "./lib/support.svelte";
  import { app, type Page } from "./lib/state.svelte";
  import Icon, { type IconName } from "./lib/Icon.svelte";
  import Setup from "./lib/Setup.svelte";
  import UpdateInfo from "./lib/UpdateInfo.svelte";
  import { updates } from "./lib/updates.svelte";
  import Home from "./pages/Home.svelte";
  import Clips from "./pages/Clips.svelte";
  import Screenshots from "./pages/Screenshots.svelte";
  import Recording from "./pages/Recording.svelte";
  import Games from "./pages/Games.svelte";
  import SettingsPage from "./pages/Settings.svelte";
  import { applyAppearance, ordered, SIDEBAR_PAGES } from "./lib/theme";

  const NAV: { id: Page; label: string; icon: IconName }[] = [
    { id: "home", label: "Home", icon: "home" },
    { id: "clips", label: "Clips", icon: "clips" },
    { id: "screenshots", label: "Screenshots", icon: "screenshots" },
    { id: "recording", label: "Recording", icon: "recording" },
    { id: "games", label: "Games", icon: "games" },
    { id: "settings", label: "Settings", icon: "settings" },
  ];

  let systemDark = $state(true);
  let dismissedWarnings = $state(false);
  const newer = $derived(updates.state && ["available", "downloading", "installing"].includes(updates.state.phase) ? updates.state.version : null);

  onMount(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    systemDark = mq.matches;
    const onChange = (e: MediaQueryListEvent) => (systemDark = e.matches);
    mq.addEventListener("change", onChange);
    void app.init();
    return () => mq.removeEventListener("change", onChange);
  });

  // Apply appearance settings to <html>.
  $effect(() => {
    const a = app.settings?.appearance;
    if (!a) return;
    applyAppearance(document.documentElement, a, a.theme === "system" ? systemDark : a.theme === "dark");
  });

  // The sidebar in the chosen order, without hidden pages. Settings always stays.
  const nav = $derived.by(() => {
    const a = app.settings?.appearance;
    if (!a) return NAV;
    return ordered(a.sidebar_order, SIDEBAR_PAGES)
      .filter((id) => id === "settings" || !a.sidebar_hidden.includes(id))
      .map((id) => NAV.find((n) => n.id === id)!)
      .filter(Boolean);
  });

  // Start on the first page in the sidebar when Home is hidden.
  let startPageChosen = false;
  $effect(() => {
    if (startPageChosen || !app.settings) return;
    startPageChosen = true;
    if (app.page === "home" && !nav.some((n) => n.id === "home")) app.page = nav[0]?.id ?? "settings";
  });

  let collapsed = $derived(app.settings?.appearance.sidebar === "collapsed");

  function toggleSidebar() {
    if (!app.settings) return;
    app.settings.appearance.sidebar = collapsed ? "expanded" : "collapsed";
    app.scheduleSave();
  }
</script>

{#if app.loadError}
  <div class="center">
    <div class="card" style="max-width: 520px">
      <h2>Luhave could not start</h2>
      <p class="muted selectable" style="margin-top: 8px">{app.loadError}</p>
    </div>
  </div>
{:else if !app.settings}
  <div class="center faint">Loading…</div>
{:else if !app.settings.general.first_run_complete || app.setupOpen}
  <Setup />
{:else}
  <div class="shell" class:collapsed>
    <nav class="sidebar">
      <div class="brand">
        <span class="logo" aria-hidden="true"></span>
        {#if !collapsed}<span class="name">Luhave</span>{/if}
      </div>
      <ul>
        {#each nav as item (item.id)}
          <li>
            <button
              class="nav-item"
              class:active={app.page === item.id}
              onclick={() => {
                app.page = item.id;
                app.openClipId = null;
              }}
              title={collapsed ? item.label : undefined}
            >
              <Icon name={item.icon} />
              {#if !collapsed}<span>{item.label}</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
      {#if app.boot?.support_page && app.settings.appearance.support_button}
        <div class="support">
          <button class="nav-item" onclick={support.open} title="Help me buy a fursuit (opens in your browser)" aria-label="Help me buy a fursuit">
            <span class="fox" aria-hidden="true">🦊</span>
            {#if !collapsed}<span>Help me buy a fursuit</span>{/if}
          </button>
          {#if support.error && !collapsed}<p class="field-error" role="alert">{support.error}</p>{/if}
        </div>
      {/if}
      <div class="sidebar-foot">
        {#if !collapsed}
          <span class="save-state faint" class:error={app.saveStatus === "error"}>
            {#if app.saveStatus === "saving"}Saving…{:else if app.saveStatus === "error"}Not saved{:else if app.saveStatus === "saved"}Saved{/if}
          </span>
        {/if}
        <button class="nav-item icon-only" onclick={toggleSidebar} title={collapsed ? "Expand sidebar" : "Collapse sidebar"}>
          <Icon name={collapsed ? "expand" : "collapse"} />
        </button>
      </div>
    </nav>

    <main class="content">
      {#if newer && updates.hidden !== newer && app.page !== "settings"}
        <div class="notice" style="margin-bottom: var(--space-4)">
          <Icon name="info" />
          <UpdateInfo onlater={() => (updates.hidden = newer)} />
        </div>
      {/if}
      {#if app.notices.length > 0}
        <div class="notice" style="margin-bottom: var(--space-4)">
          <Icon name="info" />
          <div style="flex: 1">
            {#each app.notices as n (n)}<p class="selectable">{n}</p>{/each}
          </div>
          <button class="btn" onclick={() => app.dismissNotices()}>Dismiss</button>
        </div>
      {/if}
      {#if app.boot && app.boot.warnings.length > 0 && !dismissedWarnings}
        <div class="notice warn" style="margin-bottom: var(--space-4)">
          <Icon name="info" />
          <div style="flex: 1">
            <strong>Settings need attention</strong>
            <ul class="warnings selectable">
              {#each app.boot.warnings as w (w)}<li>{w}</li>{/each}
            </ul>
          </div>
          <button class="btn" onclick={() => (dismissedWarnings = true)}>Dismiss</button>
        </div>
      {/if}

      {#if app.page === "home"}<Home />
      {:else if app.page === "clips"}<Clips />
      {:else if app.page === "screenshots"}<Screenshots />
      {:else if app.page === "recording"}<Recording />
      {:else if app.page === "games"}<Games />
      {:else}<SettingsPage />{/if}
    </main>
  </div>
{/if}

<style>
  .center {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 24px;
  }
  .shell {
    display: grid;
    grid-template-columns: 220px 1fr;
    height: 100%;
    transition: grid-template-columns var(--t-med);
  }
  .shell.collapsed {
    grid-template-columns: 60px 1fr;
  }
  .sidebar {
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    padding: var(--space-3) var(--space-2);
    min-width: 0;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 40px;
    padding: 0 10px;
    margin-bottom: var(--space-3);
  }
  .logo {
    width: 22px;
    height: 22px;
    flex: none;
    border-radius: 6px;
    background: var(--accent);
    -webkit-mask: url("/logo.svg") center / contain no-repeat;
    mask: url("/logo.svg") center / contain no-repeat;
  }
  .name {
    font-weight: 650;
    font-size: calc(15px * var(--text-scale));
    letter-spacing: -0.01em;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .nav-item {
    width: 100%;
    height: calc(var(--control-h) + 2px);
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 11px;
    border: 0;
    border-radius: var(--radius-s);
    background: transparent;
    color: var(--text-2);
    cursor: pointer;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    transition: background var(--t-fast), color var(--t-fast);
  }
  .nav-item:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .nav-item.active {
    background: var(--surface-3);
    color: var(--text);
    box-shadow: inset 2px 0 0 var(--accent);
  }
  .nav-item.icon-only {
    width: auto;
  }
  .support {
    margin-top: auto;
    margin-bottom: var(--space-2);
  }
  .support .nav-item {
    border: 1px solid var(--border);
    color: var(--text);
  }
  .fox {
    width: 18px;
    text-align: center;
    flex: none;
  }
  .support + .sidebar-foot {
    margin-top: 0;
  }
  .sidebar-foot {
    margin-top: auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-left: 11px;
  }
  .collapsed .sidebar-foot {
    padding-left: 0;
    justify-content: center;
  }
  .save-state {
    font-size: var(--fs-s);
  }
  .save-state.error {
    color: var(--danger);
  }
  .content {
    overflow-y: auto;
    padding: var(--space-5) var(--space-6);
    min-width: 0;
  }
  .warnings {
    margin: 4px 0 0;
    padding-left: 18px;
  }
</style>
