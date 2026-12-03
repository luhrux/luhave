import { BACKEND_NAMES, CODEC_NAMES, type RecordingProfile } from "./api";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000;
    i++;
  }
  return `${v.toFixed(v < 10 && i > 0 ? 1 : 0)} ${units[i]}`;
}

export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = s.toString().padStart(2, "0");
  return h > 0 ? `${h}:${m.toString().padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

export function formatSeconds(secs: number): string {
  if (secs < 60) return `${secs} s`;
  if (secs < 3600) return secs % 60 === 0 ? `${secs / 60} min` : `${Math.floor(secs / 60)} min ${secs % 60} s`;
  return `${secs / 3600} h`;
}

/** kbps → "25 Mbps" / "2.5 Mbps". */
export function formatMbps(kbps: number): string {
  const mbps = kbps / 1000;
  return `${Number.isInteger(mbps) ? mbps : mbps.toFixed(1)} Mbps`;
}

export function formatDate(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** Seconds → "1:23.45" (player and trim times). */
export function formatTimecode(secs: number): string {
  const cs = Math.max(0, Math.round(secs * 100));
  const h = Math.floor(cs / 360000);
  const m = Math.floor(cs / 6000) % 60;
  const s = ((cs % 6000) / 100).toFixed(2).padStart(5, "0");
  return h > 0 ? `${h}:${m.toString().padStart(2, "0")}:${s}` : `${m}:${s}`;
}

/** Highest video and sound bitrate (kbps); null if the rate control has no limit. */
export function peakKbps(p: RecordingProfile, audioTracks: number): number | null {
  const rc = p.video.rate_control;
  const video = rc.mode === "cbr" ? rc.bitrate_kbps : rc.mode === "vbr" ? rc.max_kbps : rc.mode === "cq" ? (rc.max_kbps ?? null) : null;
  return video == null ? null : video + p.audio.bitrate_kbps * audioTracks;
}

export function rcSummary(p: RecordingProfile | undefined): string {
  if (!p) return "—";
  const rc = p.video.rate_control;
  switch (rc.mode) {
    case "cbr":
      return `CBR · ${formatMbps(rc.bitrate_kbps)}`;
    case "vbr":
      return `VBR · ${formatMbps(rc.target_kbps)} target, ${formatMbps(rc.max_kbps)} max`;
    case "cqp":
      return `CQP · QP ${rc.qp}`;
    case "cq":
      return `CQ · quality ${rc.quality}${rc.max_kbps ? `, ${formatMbps(rc.max_kbps)} cap` : ""}`;
    case "crf":
      return `CRF · ${rc.crf}`;
  }
}

export function videoSummary(p: RecordingProfile | undefined): string {
  if (!p) return "—";
  const v = p.video;
  const res = v.resolution.kind === "native" ? "Display resolution" : `${v.resolution.width}×${v.resolution.height}`;
  return `${res} · ${v.fps} FPS · ${CODEC_NAMES[v.codec]} · encoder: ${v.encoder === "auto" ? "automatic" : BACKEND_NAMES[v.encoder]}`;
}
