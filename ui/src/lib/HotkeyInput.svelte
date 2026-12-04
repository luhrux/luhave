<script lang="ts">
  import { hotkeys } from "./hotkeys.svelte";

  // Click, then press a key combination. Escape cancels; Backspace/Delete clears.
  let {
    value,
    invalid = false,
    onchange,
  }: { value: string | null; invalid?: boolean; onchange: (v: string | null) => void } = $props();

  let recording = $state(false);
  let unusable = $state(false);

  const CODE_MAP: Record<string, string> = {
    Space: "Space", Tab: "Tab", Enter: "Enter", Insert: "Insert", Home: "Home", End: "End",
    PageUp: "PageUp", PageDown: "PageDown", ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left",
    ArrowRight: "Right", PrintScreen: "PrintScreen", ScrollLock: "ScrollLock", Pause: "Pause",
    Minus: "Minus", Equal: "Equal", BracketLeft: "BracketLeft", BracketRight: "BracketRight",
    Backslash: "Backslash", Semicolon: "Semicolon", Quote: "Quote", Comma: "Comma", Period: "Period",
    Slash: "Slash", Backquote: "Backquote", IntlBackslash: "IntlBackslash", IntlRo: "IntlRo", IntlYen: "IntlYen",
    NumpadComma: "NumpadComma", NumpadAdd: "NumpadAdd", NumpadSubtract: "NumpadSubtract",
    NumpadMultiply: "NumpadMultiply", NumpadDivide: "NumpadDivide", NumpadDecimal: "NumpadDecimal",
  };

  const MODIFIERS = ["Control", "Alt", "AltGraph", "Shift", "Meta"];

  // By place, not by what is printed there; the label comes from the keyboard layout.
  function keyName(e: KeyboardEvent): string | null {
    const c = e.code;
    if (/^Key[A-Z]$/.test(c)) return c.slice(3);
    if (/^Digit[0-9]$/.test(c)) return c.slice(5);
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(c)) return c;
    if (/^Numpad[0-9]$/.test(c)) return c;
    return CODE_MAP[c] ?? null;
  }

  function onkeydown(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      recording = false;
      return;
    }
    if ((e.key === "Backspace" || e.key === "Delete") && !e.ctrlKey && !e.altKey && !e.metaKey) {
      recording = false;
      onchange(null);
      return;
    }
    const key = keyName(e);
    if (!key) {
      unusable = !MODIFIERS.includes(e.key);
      return;
    }
    const parts: string[] = [];
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    if (e.metaKey) parts.push("Super");
    parts.push(key);
    recording = false;
    onchange(parts.join("+"));
  }
</script>

<button
  class="input hotkey"
  class:recording
  class:invalid
  onclick={() => ((recording = !recording), (unusable = false))}
  onblur={() => (recording = false)}
  {onkeydown}
>
  {#if recording}
    <span class="faint">{unusable ? "This key cannot be used, try another" : "Press keys… (Esc cancels, Backspace clears)"}</span>
  {:else if value}
    {#each hotkeys.keys(value) as k, i (i)}<kbd>{k}</kbd>{/each}
  {:else}
    <span class="faint">Not set</span>
  {/if}
</button>

<style>
  .hotkey {
    min-width: 220px;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    cursor: pointer;
    text-align: left;
  }
  .hotkey.recording {
    border-color: var(--accent);
  }
  kbd {
    font-family: var(--font);
    font-size: var(--fs-s);
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--surface-3);
    border: 1px solid var(--border);
  }
</style>
