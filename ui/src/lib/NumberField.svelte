<script lang="ts">
  // Numeric input with an optional slider. `value` is always a valid integer in storage units;
  // `scale` converts to what is displayed (e.g. kbps → Mbps with scale 1000). While the text
  // is not a usable number the field is marked and the last valid value is kept.
  let {
    value,
    onchange,
    label,
    unit = "",
    scale = 1,
    min = 0,
    max = undefined,
    slider = undefined,
    invalid = false,
  }: {
    value: number;
    onchange: (v: number) => void;
    label: string;
    unit?: string;
    scale?: number;
    /** Limits in storage units. */
    min?: number;
    max?: number;
    /** Slider range in displayed units. */
    slider?: { min: number; max: number; step?: number };
    invalid?: boolean;
  } = $props();

  let text = $state<string | null>(null);
  const shown = $derived(text ?? String(value / scale));

  function parse(t: string): number | null {
    const n = Number(t.trim().replace(",", "."));
    if (t.trim() === "" || !Number.isFinite(n)) return null;
    const v = Math.round(n * scale);
    return v < min || (max != null && v > max) ? null : v;
  }
  const bad = $derived(text != null && parse(text) == null);

  function typed(t: string) {
    text = t;
    const v = parse(t);
    if (v != null && v !== value) onchange(v);
  }
</script>

<div class="row">
  {#if slider}
    <input
      type="range"
      aria-label={`${label} slider`}
      min={slider.min}
      max={Math.max(slider.max, Math.ceil(value / scale))}
      step={slider.step ?? 1}
      value={value / scale}
      oninput={(e) => {
        text = null;
        onchange(Math.round(Number(e.currentTarget.value) * scale));
      }}
    />
  {/if}
  <input
    class="input num"
    class:invalid={bad || invalid}
    inputmode="decimal"
    aria-label={label}
    value={shown}
    oninput={(e) => typed(e.currentTarget.value)}
    onblur={() => (text = null)}
  />
  {#if unit}<span class="muted unit">{unit}</span>{/if}
</div>

<style>
  .row {
    gap: var(--space-2);
  }
  .num {
    width: 84px;
  }
  .unit {
    min-width: 34px;
  }
  input[type="range"] {
    width: 180px;
  }
</style>
