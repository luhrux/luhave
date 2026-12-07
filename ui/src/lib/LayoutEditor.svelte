<script lang="ts">
  // Settings → Layout: which boxes are on Home and which pages are in the sidebar, in which order.
  import type { Settings } from "./api";
  import { app } from "./state.svelte";
  import OrderList from "./OrderList.svelte";
  import { HOME_LABELS, HOME_SECTIONS, ordered, SIDEBAR_PAGES } from "./theme";

  const a = $derived((app.settings as Settings).appearance);
  const save = () => app.scheduleSave();

  const PAGE_LABELS: Record<string, string> = {
    home: "Home",
    clips: "Clips",
    screenshots: "Screenshots",
    recording: "Recording",
    games: "Games",
    settings: "Settings",
  };

  const isDefault = $derived(
    a.home_order.length + a.home_hidden.length + a.sidebar_order.length + a.sidebar_hidden.length === 0,
  );

  function reset() {
    a.home_order = [];
    a.home_hidden = [];
    a.sidebar_order = [];
    a.sidebar_hidden = [];
    save();
  }
</script>

<section class="card">
  <div class="row between">
    <h2>Layout</h2>
    <button class="btn" disabled={isDefault} onclick={reset}>Reset layout</button>
  </div>
  <p class="muted">Drag entries or use the arrows to change the order. Untick what you do not need.</p>

  <div class="lists">
    <div>
      <h3>Home page</h3>
      <OrderList
        items={ordered(a.home_order, HOME_SECTIONS)}
        hidden={a.home_hidden}
        labels={HOME_LABELS}
        onchange={(order, hidden) => {
          a.home_order = order;
          a.home_hidden = hidden;
          save();
        }}
      />
    </div>
    <div>
      <h3>Sidebar</h3>
      <OrderList
        items={ordered(a.sidebar_order, SIDEBAR_PAGES)}
        hidden={a.sidebar_hidden}
        labels={PAGE_LABELS}
        locked={["settings"]}
        lockedHint="always shown"
        onchange={(order, hidden) => {
          a.sidebar_order = order;
          a.sidebar_hidden = hidden.filter((h) => h !== "settings");
          save();
        }}
      />
    </div>
  </div>
</section>

<style>
  .between {
    justify-content: space-between;
  }
  .lists {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--space-5);
    margin-top: var(--space-3);
  }
  h3 {
    margin-bottom: var(--space-2);
  }
</style>
