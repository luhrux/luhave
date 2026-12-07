<script lang="ts">
  // A list to put in order (drag, or the arrow buttons) and to show or hide entries.
  import Icon from "./Icon.svelte";

  let {
    items,
    hidden,
    labels,
    locked = [],
    lockedHint = "",
    onchange,
  }: {
    /** Ids in their current order. */
    items: string[];
    hidden: string[];
    labels: Record<string, string>;
    /** Ids that cannot be hidden. */
    locked?: string[];
    lockedHint?: string;
    onchange: (order: string[], hidden: string[]) => void;
  } = $props();

  let dragging = $state<string | null>(null);
  let over = $state<string | null>(null);

  function move(from: number, to: number) {
    if (to < 0 || to >= items.length || from === to) return;
    const next = [...items];
    const [id] = next.splice(from, 1);
    next.splice(to, 0, id!);
    onchange(next, hidden);
  }

  function toggle(id: string, show: boolean) {
    onchange(items, show ? hidden.filter((h) => h !== id) : [...hidden, id]);
  }

  function drop(target: string) {
    if (dragging) move(items.indexOf(dragging), items.indexOf(target));
    dragging = over = null;
  }
</script>

<ul class="order">
  {#each items as id, i (id)}
    <li
      class:dragging={dragging === id}
      class:over={over === id && dragging !== id}
      class:off={hidden.includes(id)}
      draggable="true"
      ondragstart={(e) => {
        dragging = id;
        e.dataTransfer?.setData("text/plain", id);
        if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      }}
      ondragover={(e) => {
        if (!dragging) return;
        e.preventDefault();
        over = id;
      }}
      ondragleave={() => over === id && (over = null)}
      ondrop={(e) => {
        e.preventDefault();
        drop(id);
      }}
      ondragend={() => (dragging = over = null)}
    >
      <span class="grip" aria-hidden="true"><Icon name="grip" size={16} /></span>
      <label class="name">
        <input
          type="checkbox"
          checked={!hidden.includes(id)}
          disabled={locked.includes(id)}
          onchange={(e) => toggle(id, e.currentTarget.checked)}
        />
        <span>{labels[id] ?? id}</span>
        {#if locked.includes(id) && lockedHint}<span class="faint hint">{lockedHint}</span>{/if}
      </label>
      <button class="btn icon" disabled={i === 0} onclick={() => move(i, i - 1)} aria-label="Move {labels[id]} up"><Icon name="up" size={16} /></button>
      <button class="btn icon" disabled={i === items.length - 1} onclick={() => move(i, i + 1)} aria-label="Move {labels[id]} down"><Icon name="down" size={16} /></button>
    </li>
  {/each}
</ul>

<style>
  .order {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 4px var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-s);
    background: var(--surface-2);
  }
  li.dragging {
    opacity: 0.5;
  }
  li.over {
    border-color: var(--accent);
  }
  li.off .name span:first-of-type {
    color: var(--text-3);
  }
  .grip {
    color: var(--text-3);
    cursor: grab;
    display: flex;
  }
  .name {
    flex: 1;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    cursor: pointer;
    min-width: 0;
  }
  .hint {
    font-size: var(--fs-s);
  }
  .icon {
    width: var(--control-h);
    padding: 0;
    justify-content: center;
  }
</style>
