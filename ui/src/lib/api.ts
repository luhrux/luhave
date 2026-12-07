// Typed wrappers around the Rust IPC commands. Types mirror the serde shapes in
// crates/luhave-settings and crates/luhave-library (snake_case on both sides).
import { invoke } from "@tauri-apps/api/core";

export type Theme = "dark" | "light" | "system";
export type Density = "comfortable" | "compact";
export type SidebarMode = "expanded" | "collapsed";
export type GridSize = "small" | "medium" | "large";
export type VideoCodec = "h264" | "hevc" | "av1";
export type EncoderChoice = "auto" | "nvenc" | "amf" | "qsv" | "vaapi" | "software";
export type QualityPreset = "low" | "balanced" | "high" | "very_high" | "near_lossless";

export type Resolution = { kind: "native" } | { kind: "fixed"; width: number; height: number };

export type RateControl =
  | { mode: "cbr"; bitrate_kbps: number }
  | { mode: "vbr"; target_kbps: number; max_kbps: number; min_kbps?: number }
  | { mode: "cqp"; qp: number }
  | { mode: "cq"; quality: number; max_kbps?: number }
  | { mode: "crf"; crf: number };

export interface AdvancedVideo {
  preset: string | null;
  tune: string | null;
  b_frames: number | null;
  lookahead_frames: number | null;
  spatial_aq: boolean | null;
  temporal_aq: boolean | null;
  psy_tuning: boolean | null;
  multipass: string | null;
  profile: string | null;
  level: string | null;
}

export interface RecordingProfile {
  id: string;
  name: string;
  video: {
    codec: VideoCodec;
    encoder: EncoderChoice;
    resolution: Resolution;
    fps: number;
    rate_control: RateControl;
    keyframe_interval_ms: number;
    advanced: AdvancedVideo;
  };
  audio: { codec: "aac" | "opus"; bitrate_kbps: number; sample_rate: number };
}

export interface AudioSource {
  enabled: boolean;
  volume: number;
  device_id: string | null;
}

export interface Hotkeys {
  save_replay: string | null;
  save_short_replay: string | null;
  toggle_recording: string | null;
  pause_recording: string | null;
  take_screenshot: string | null;
  toggle_mic_mute: string | null;
  open_app: string | null;
  toggle_overlay: string | null;
}

export interface GameRule {
  key: string;
  name: string;
  excluded: boolean;
  /** null = the profile chosen on the Recording page. */
  replay_profile_id: string | null;
  recording_profile_id: string | null;
}

export interface Game {
  key: string;
  name: string;
  source: "manual" | "known" | "library";
  executable: string;
}

export const GAMES_STATE_EVENT = "games-state";
export interface GamesState {
  supported: boolean;
  current: Game | null;
  running: Game[];
  error: string | null;
  replay_profile_id: string;
  recording_profile_id: string;
}

/** A program that can be added as a game. */
export interface GameCandidate {
  key: string;
  executable: string;
  title: string;
}

export type CaptureSource =
  | { kind: "main_display" }
  | { kind: "display"; id: string; name: string }
  | { kind: "game" }
  | { kind: "window"; executable: string; title: string };

export interface SourceChoices {
  displays: { id: string; name: string; width: number; height: number; primary: boolean }[];
  windows: { executable: string; title: string }[];
}

export interface Settings {
  version: number;
  general: { first_run_complete: boolean; start_minimized: boolean; close_to_tray: boolean; hotkey_sound: boolean; menu_entry: boolean; check_updates: boolean };
  appearance: {
    theme: Theme;
    accent: string;
    density: Density;
    sidebar: SidebarMode;
    clip_grid_size: GridSize;
    reduce_motion: boolean;
    support_button: boolean;
    colors_dark: ThemeColors;
    colors_light: ThemeColors;
    font: string | null;
    text_scale: number;
    corners: Corners;
    home_order: string[];
    home_hidden: string[];
    sidebar_order: string[];
    sidebar_hidden: string[];
  };
  storage: { clips_dir: string | null; screenshots_dir: string | null };
  capture: { source: CaptureSource };
  replay: { enabled: boolean; duration_secs: number; short_secs: number; max_memory_mb: number; profile_id: string };
  recording: { profile_id: string };
  screenshots: { format: "png" | "jpeg"; jpeg_quality: number; notify: boolean };
  audio: { game: AudioSource; system: AudioSource; microphone: AudioSource; separate_tracks: boolean };
  hotkeys: Hotkeys;
  overlay: {
    enabled: boolean;
    corner: "top_left" | "top_right" | "bottom_left" | "bottom_right";
    recording: boolean;
    messages: boolean;
  };
  games: { enabled: boolean; replay_only_in_games: boolean; rules: GameRule[] };
  profiles: RecordingProfile[];
}

export interface ValidationIssue {
  field: string;
  message: string;
}

/** Error shape returned by every command. */
export interface CommandError {
  message: string;
  issues: ValidationIssue[];
}

export interface AppPathsInfo {
  config_dir: string;
  data_dir: string;
  log_dir: string;
  default_clips_dir: string;
  default_screenshots_dir: string;
  portable: boolean;
}

export interface Bootstrap {
  settings: Settings;
  warnings: string[];
  paths: AppPathsInfo;
  version: string;
  os: string;
  support_page: boolean;
  /** Linux: runs from one file, which can be in the applications menu. */
  appimage: boolean;
}

export interface StorageInfo {
  path: string;
  available_bytes: number | null;
  total_bytes: number | null;
}

export type SizeEstimate = { kind: "approx"; bytes: number } | { kind: "at_most"; bytes: number } | { kind: "unknown" };

export interface DurationEstimate {
  seconds: number;
  estimate: SizeEstimate;
}

export type ClipKind = "replay" | "recording" | "export";
export type ClipSort = "newest" | "oldest" | "largest" | "longest" | "title";

export type ColorKey = "background" | "sidebar" | "panel" | "border" | "text" | "text_secondary";
/** Own colours (#rrggbb); null = the theme's own. */
export type ThemeColors = Record<ColorKey, string | null>;
export type Corners = "square" | "normal" | "round";
export interface ThemeFile {
  luhave_theme_version: number;
  accent: string;
  density: Density;
  colors_dark: ThemeColors;
  colors_light: ThemeColors;
  font: string | null;
  text_scale: number;
  corners: Corners;
}

export interface BatchResult {
  done: number;
  errors: string[];
}

export interface Clip {
  id: number;
  path: string;
  title: string;
  kind: ClipKind;
  game_id: number | null;
  game_name: string | null;
  created_at_ms: number;
  duration_ms: number;
  width: number | null;
  height: number | null;
  fps: number | null;
  video_codec: string | null;
  encoder: string | null;
  audio_tracks: number;
  size_bytes: number;
  favorite: boolean;
  thumbnail_path: string | null;
}

export interface ClipQuery {
  search: string | null;
  game_id: number | null;
  kind: ClipKind | null;
  favorites_only: boolean;
  sort: ClipSort;
  limit: number;
  offset: number;
}

export interface ClipPage {
  items: Clip[];
  total: number;
}

export interface LibraryStats {
  clip_count: number;
  total_bytes: number;
}

export type Backend = "nvenc" | "amf" | "qsv" | "vaapi" | "software";

export type ProbeStatus =
  | { state: "available" }
  | { state: "unavailable"; reason: string }
  | { state: "not_compiled"; reason: string }
  | { state: "not_probed"; reason: string };

export interface RcSupport {
  mode: "cbr" | "vbr" | "cqp" | "cq" | "crf";
  supported: boolean;
  reason: string | null;
}

export interface EncoderProbe {
  codec: VideoCodec;
  backend: Backend;
  ffmpeg_name: string | null;
  status: ProbeStatus;
  rate_controls: RcSupport[];
  presets: string[];
  tunes: string[];
  profiles: string[];
  multipass: string[];
  levels: string[];
  advanced: { lookahead: boolean; spatial_aq: boolean; temporal_aq: boolean };
  pixel_formats: string[];
  probe_ms: number;
}

export interface ProfileHints {
  width: number;
  height: number;
  presets: { preset: QualityPreset; rate_control: RateControl }[];
  cqp: [number, number];
  cq: [number, number];
  crf: [number, number];
}

export interface SetupOption {
  width: number;
  height: number;
  fps: number;
  /** Measured pictures per second; null if the encoder refused. */
  speed_fps: number | null;
  recommended: boolean;
  replay: RecordingProfile;
  recording: RecordingProfile;
}

export type SetupCheck =
  | { state: "waiting" }
  | { state: "failed"; reason: string }
  | { state: "ready"; backend: Backend; options: SetupOption[]; slow: boolean };

export type ProfileCheck =
  | { state: "invalid"; issues: ValidationIssue[] }
  | { state: "waiting" }
  | { state: "failed"; backend: Backend | null; reason: string }
  | {
      state: "works";
      backend: Backend;
      width: number;
      height: number;
      result: { encoder: string; speed_fps: number; warnings: string[] };
    };

export interface ProbeReport {
  ffmpeg_version: string;
  ffmpeg_license: string;
  encoders: EncoderProbe[];
  duration_ms: number;
}

export type Resolved =
  | { kind: "ok"; backend: Backend; ffmpeg_name: string; auto: boolean }
  | { kind: "unavailable"; reason: string };

export interface ProfileEncoder {
  profile_id: string;
  profile_name: string;
  codec: VideoCodec;
  resolved: Resolved;
}

export interface EncoderStatus {
  report: ProbeReport | null;
  replay: ProfileEncoder | null;
  recording: ProfileEncoder | null;
  replay_now: ProfileEncoder | null;
  recording_now: ProfileEncoder | null;
}

export const BACKEND_NAMES: Record<Backend, string> = {
  nvenc: "NVIDIA NVENC",
  amf: "AMD AMF",
  qsv: "Intel Quick Sync",
  vaapi: "VA-API",
  software: "Processor (CPU)",
};

export const CODEC_NAMES: Record<VideoCodec, string> = { h264: "H.264", hevc: "HEVC", av1: "AV1" };

export const ENCODERS_READY_EVENT = "encoders-ready";
export const RECORDING_STATE_EVENT = "recording-state";
export const LIBRARY_CHANGED_EVENT = "library-changed";
export const NOTICES_EVENT = "notices";
export const THUMBNAIL_READY_EVENT = "thumbnail-ready";
export const REPLAY_STATE_EVENT = "replay-state";
export const HOTKEYS_STATE_EVENT = "hotkeys-state";

export const OVERLAY_STATE_EVENT = "overlay-state";

export interface OverlayState {
  /** Why it cannot be shown on this computer. */
  error: string | null;
  hidden: boolean;
}

export const UPDATES_EVENT = "updates";
export const SHARE_EVENT = "share-progress";

/** A clip that is online behind a link (see app/src/share.rs). */
export interface ShareLink {
  id: string;
  clip_id: number;
  title: string;
  url: string;
  created_at_ms: number;
  expires_at_ms: number;
  size_bytes: number;
}

export interface ShareInfo {
  server: boolean;
  available: boolean;
  reason: string | null;
  keep_days: number;
  max_mb: number;
  link: ShareLink | null;
  busy_with: number | null;
  estimated_mb: number | null;
  width: number | null;
  height: number | null;
  fps: number | null;
  max_seconds: number | null;
  too_long: boolean;
}

export interface ShareProgress {
  clip_id: number;
  stage: "preparing" | "uploading" | "done" | "failed";
  percent: number;
}

export interface UpdatesState {
  phase: "unknown" | "checking" | "up_to_date" | "available" | "downloading" | "installing";
  /** Whether this build knows where to look. */
  supported: boolean;
  /** Whether this copy can replace itself. */
  can_install: boolean;
  version: string | null;
  notes: string | null;
  progress: number | null;
  error: string | null;
}

export interface HotkeysState {
  /** Who decides about the keys; "xwayland": Luhave, but only while an X11 program has the keyboard. */
  manager: "luhave" | "xwayland" | "desktop";
  desktop_settings: boolean;
  command: string;
  /** What is printed on keys, by their names in the settings (places on a US keyboard). */
  labels: Record<string, string>;
  list: HotkeyStatus[];
}

export interface HotkeyStatus {
  action: keyof Hotkeys;
  binding: string | null;
  state: "active" | "in_use" | "failed" | "unbound" | "asking";
  message: string | null;
}

export interface ReplayStatus {
  active: boolean;
  target_secs: number;
  buffered_secs: number;
  buffered_bytes: number;
  max_bytes: number;
  encoder: string | null;
  width: number;
  height: number;
  fps: number;
}

export interface ReplayUiState {
  enabled: boolean;
  status: ReplayStatus | null;
  error: string | null;
  last_saved: { output: string; duration_secs: number; bytes: number; clip_id: number | null } | null;
  waiting_for_encoders: boolean;
  waiting_for_game: boolean;
}

export interface RecordingSummary {
  output: string;
  encoder: string;
  width: number;
  height: number;
  fps: number;
  duration_secs: number;
  captured_frames: number;
  encoded_frames: number;
  repeated_frames: number;
  superseded_frames: number;
  dropped_pool_exhausted: number;
  skipped_ticks: number;
  convert_errors: number;
  bytes: number;
}

export interface RecordingState {
  active: boolean;
  paused: boolean;
  /** Recorded so far, without pauses. */
  recorded_ms: number;
  output: string | null;
  encoder: string | null;
  profile_name: string | null;
  last: { summary: RecordingSummary; clip_id: number | null } | null;
  error: string | null;
}

export function isCommandError(e: unknown): e is CommandError {
  return typeof e === "object" && e !== null && "message" in e && "issues" in e;
}

export function errorMessage(e: unknown): string {
  if (isCommandError(e)) return e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

export interface Screenshot {
  id: number;
  path: string;
  game_name: string | null;
  created_at_ms: number;
  width: number;
  height: number;
  size_bytes: number;
  /** null if the file is gone or unreadable. */
  thumbnail_path: string | null;
}

export const api = {
  bootstrap: () => invoke<Bootstrap>("bootstrap"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  storageInfo: (path: string) => invoke<StorageInfo>("storage_info", { path }),
  libraryStats: () => invoke<LibraryStats>("library_stats"),
  listClips: (query: ClipQuery) => invoke<ClipPage>("list_clips", { query }),
  sizeEstimates: (profile: RecordingProfile, audioTracks: number) =>
    invoke<DurationEstimate[]>("size_estimates", { profile, audioTracks }),
  /** Measures several sizes; takes some seconds. */
  setupCheck: () => invoke<SetupCheck>("setup_check"),
  checkProfile: (profile: RecordingProfile) => invoke<ProfileCheck>("check_profile", { profile }),
  profileHints: (video: RecordingProfile["video"]) => invoke<ProfileHints>("profile_hints", { video }),
  /** Both open a native file dialog; null when cancelled. */
  exportProfile: (profile: RecordingProfile) => invoke<string | null>("export_profile", { profile }),
  importProfile: () => invoke<RecordingProfile | null>("import_profile"),
  /** Both open a native file dialog; null when cancelled. */
  exportTheme: (appearance: Settings["appearance"]) => invoke<string | null>("export_theme", { appearance }),
  importTheme: () => invoke<ThemeFile | null>("import_theme"),
  openFolder: (kind: "logs" | "data" | "clips" | "screenshots") => invoke<void>("open_folder", { kind }),
  openSupportPage: () => invoke<void>("open_support_page"),
  gamesState: () => invoke<GamesState>("games_state"),
  runningPrograms: () => invoke<GameCandidate[]>("running_programs"),
  /** Opens a native file dialog; null when cancelled. */
  pickGame: () => invoke<GameCandidate | null>("pick_game"),
  libraryGames: () => invoke<{ id: number; name: string; executable: string }[]>("library_games"),
  openClip: (id: number) => invoke<{ clip: Clip; file_exists: boolean; url: string | null }>("open_clip", { id }),
  setClipFavorite: (id: number, favorite: boolean) => invoke<Clip>("set_clip_favorite", { id, favorite }),
  renameClip: (id: number, title: string) => invoke<Clip>("rename_clip", { id, title }),
  deleteClip: (id: number) => invoke<void>("delete_clip", { id }),
  /** Goes on after a clip that fails; `errors` has one message per failed clip. */
  deleteClips: (ids: number[]) => invoke<BatchResult>("delete_clips", { ids }),
  setClipsFavorite: (ids: number[], favorite: boolean) => invoke<BatchResult>("set_clips_favorite", { ids, favorite }),
  revealClip: (id: number) => invoke<void>("reveal_clip", { id }),
  trimClip: (id: number, startMs: number, endMs: number) => invoke<Clip>("trim_clip", { id, startMs, endMs }),
  /** Linux only: the desktop asks the user. */
  chooseSource: () => invoke<void>("choose_source"),
  captureSources: () => invoke<SourceChoices>("capture_sources"),
  /** Saves a picture of what is set to be recorded; returns its id. */
  takeScreenshot: () => invoke<number>("take_screenshot"),
  listScreenshots: (limit: number, offset: number) =>
    invoke<{ items: Screenshot[]; total: number }>("list_screenshots", { limit, offset }),
  /** False if the file was moved or deleted. */
  openScreenshot: (id: number) => invoke<boolean>("open_screenshot", { id }),
  revealScreenshot: (id: number) => invoke<void>("reveal_screenshot", { id }),
  /** The image file's bytes. */
  screenshotBytes: (id: number) => invoke<ArrayBuffer>("screenshot_bytes", { id }),
  deleteScreenshot: (id: number) => invoke<void>("delete_screenshot", { id }),
  overlayState: () => invoke<OverlayState>("overlay_state"),
  tryOverlay: () => invoke<void>("try_overlay"),
  encoderStatus: () => invoke<EncoderStatus>("encoder_status"),
  notices: () => invoke<string[]>("notices"),
  dismissNotices: () => invoke<void>("dismiss_notices"),
  replayState: () => invoke<ReplayUiState>("replay_state"),
  trayVisible: () => invoke<boolean>("tray_visible"),
  quit: () => invoke<void>("quit"),
  shareSupported: () => invoke<boolean>("share_supported"),
  shareInfo: (clipId: number) => invoke<ShareInfo>("share_info", { clipId }),
  shareClip: (clipId: number) => invoke<ShareLink>("share_clip", { clipId }),
  shareCancel: () => invoke<void>("share_cancel"),
  shareList: () => invoke<ShareLink[]>("share_list"),
  shareDelete: (id: string) => invoke<void>("share_delete", { id }),
  shareOpen: (id: string) => invoke<void>("share_open", { id }),
  updatesState: () => invoke<UpdatesState>("updates_state"),
  checkUpdates: () => invoke<void>("check_updates"),
  installUpdate: () => invoke<void>("install_update"),
  openUpdatePage: () => invoke<void>("open_update_page"),
  hotkeysState: () => invoke<HotkeysState>("hotkeys_state"),
  /** Linux only: the desktop's settings, or its question once more. */
  configureHotkeys: () => invoke<void>("configure_hotkeys"),
  saveReplay: (seconds?: number) => invoke<ReplayUiState>("save_replay", { seconds: seconds ?? null }),
  recordingState: () => invoke<RecordingState>("recording_state"),
  startRecording: () => invoke<RecordingState>("start_recording"),
  stopRecording: () => invoke<RecordingState>("stop_recording"),
  pauseRecording: (paused: boolean) => invoke<RecordingState>("pause_recording", { paused }),
};
