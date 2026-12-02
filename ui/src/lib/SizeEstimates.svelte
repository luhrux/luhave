<script lang="ts">
  import { api, errorMessage, type DurationEstimate, type RecordingProfile } from "./api";
  import { formatBytes, formatSeconds } from "./format";

  let { profile, tracks }: { profile: RecordingProfile; tracks: number } = $props();

  let estimates = $state<DurationEstimate[]>([]);
  let error = $state<string | null>(null);
  let seq = 0;
  $effect(() => {
    const mine = ++seq;
    api.sizeEstimates($state.snapshot(profile) as RecordingProfile, tracks).then(
      (r) => mine === seq && ((estimates = r), (error = null)),
      (e) => mine === seq && (error = errorMessage(e)),
    );
  });

  const basis = $derived.by(() => {
    const rc = profile.video.rate_control;
    if (rc.mode === "cbr") return "Based on the configured bitrate";
    if (rc.mode === "vbr") return "Based on the target bitrate; real VBR files vary with how busy the scene is";
    if (rc.mode === "cq" && rc.max_kbps) return "Upper limit from the bitrate cap; calm scenes are much smaller";
    return "Quality-based modes use whatever bitrate the scene needs, so the size cannot be predicted";
  });
</script>

<div class="estimates">
  <h3>Estimated file size</h3>
  <p class="hint faint">
    {basis}. Includes {tracks} audio track{tracks === 1 ? "" : "s"}{tracks ? ` at ${profile.audio.bitrate_kbps} kbps${tracks > 1 ? " each" : ""}` : ""}.
  </p>
  {#if error}
    <p class="field-error">{error}</p>
  {:else if estimates.some((e) => e.estimate.kind !== "unknown")}
    <dl>
      {#each estimates as e (e.seconds)}
        <div>
          <dt class="faint">{formatSeconds(e.seconds)}</dt>
          <dd>
            {#if e.estimate.kind === "approx"}≈ {formatBytes(e.estimate.bytes)}
            {:else if e.estimate.kind === "at_most"}up to {formatBytes(e.estimate.bytes)}
            {:else}—{/if}
          </dd>
        </div>
      {/each}
    </dl>
  {/if}
</div>

<style>
  .estimates {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .hint,
  dt {
    font-size: var(--fs-s);
  }
  dl {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(110px, 1fr));
    gap: var(--space-2);
  }
  dl > div {
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-s);
    background: var(--surface-2);
  }
  dd {
    margin: 0;
  }
</style>
