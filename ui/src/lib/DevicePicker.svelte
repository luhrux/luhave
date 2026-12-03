<script lang="ts">
  import { audio } from "./audio.svelte";
  import { app } from "./state.svelte";

  let { which, label }: { which: "system" | "microphone"; label: string } = $props();

  const s = $derived(app.settings!.audio[which]);
  const devices = $derived(which === "system" ? audio.devices.outputs : audio.devices.inputs);
  const standard = $derived(devices.find((d) => d.default)?.name);
  const missing = $derived(s.device_id != null && !devices.some((d) => d.id === s.device_id));
</script>

<select
  class="input pick"
  aria-label={label}
  value={s.device_id ?? ""}
  onfocus={() => audio.refreshDevices()}
  onchange={(e) => {
    s.device_id = e.currentTarget.value || null;
    app.scheduleSave();
  }}
>
  <option value="">{app.linux ? "System" : "Windows"} default{standard ? ` (${standard})` : ""}</option>
  {#if missing}<option value={s.device_id}>Chosen device (not connected)</option>{/if}
  {#each devices as d (d.id)}<option value={d.id}>{d.name}</option>{/each}
</select>

<style>
  .pick {
    width: 260px;
  }
</style>
