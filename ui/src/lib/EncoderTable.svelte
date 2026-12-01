<script lang="ts">
  // Diagnostics: every codec × encoder pair the probe tested, with verified modes.
  import { BACKEND_NAMES, CODEC_NAMES, type EncoderProbe } from "./api";
  import { encoders } from "./encoders.svelte";

  const report = $derived(encoders.status?.report ?? null);

  function statusText(e: EncoderProbe): string {
    switch (e.status.state) {
      case "available":
        return "Available";
      case "unavailable":
        return "Not available";
      case "not_compiled":
        return "Not included";
      case "not_probed":
        return "Not tested";
    }
  }
  const reason = (e: EncoderProbe) => ("reason" in e.status ? e.status.reason : null);
</script>

{#if encoders.error}
  <p class="field-error">{encoders.error}</p>
{:else if !report}
  <p class="faint">Testing encoders on this computer…</p>
{:else}
  <p class="faint small">
    Each encoder was tested by encoding real 1080p frames with every rate-control mode
    ({report.duration_ms} ms). FFmpeg {report.ffmpeg_version} · {report.ffmpeg_license}.
  </p>
  <table class="plain">
    <thead>
      <tr><th>Codec</th><th>Encoder</th><th>Status</th><th>Verified modes</th></tr>
    </thead>
    <tbody>
      {#each report.encoders as e (e.codec + e.backend)}
        <tr title={reason(e) ?? ""}>
          <td>{CODEC_NAMES[e.codec]}</td>
          <td>{BACKEND_NAMES[e.backend]}</td>
          <td>
            <span class="badge"><span class="dot" class:ok={e.status.state === "available"}></span>{statusText(e)}</span>
            {#if reason(e)}<div class="faint small reason">{reason(e)}</div>{/if}
          </td>
          <td class="mono small">
            {#if e.status.state === "available"}
              {e.rate_controls.filter((r) => r.supported).map((r) => r.mode.toUpperCase()).join(" · ")}
            {:else}—{/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<style>
  .small {
    font-size: var(--fs-s);
  }
  .reason {
    margin-top: 2px;
    max-width: 420px;
    user-select: text;
  }
  td {
    vertical-align: top;
  }
</style>
