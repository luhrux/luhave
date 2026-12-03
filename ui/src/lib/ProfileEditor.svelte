<script lang="ts">
  import {
    BACKEND_NAMES,
    CODEC_NAMES,
    type AdvancedVideo,
    type Backend,
    type EncoderChoice,
    type QualityPreset,
    type RateControl,
    type RecordingProfile,
    type Settings,
    type VideoCodec,
  } from "./api";
  import { app } from "./state.svelte";
  import { editor, sameJson } from "./profiles.svelte";
  import { encoders } from "./encoders.svelte";
  import { recording } from "./recording.svelte";
  import { formatMbps } from "./format";
  import NumberField from "./NumberField.svelte";
  import SizeEstimates from "./SizeEstimates.svelte";

  let { tracks }: { tracks: number } = $props();

  const d = $derived(editor.draft as RecordingProfile);
  const v = $derived(d.video);
  const adv = $derived(d.video.advanced);
  const rc = $derived(d.video.rate_control);
  const s = $derived(app.settings as Settings);
  const report = $derived(encoders.status?.report ?? null);

  const CODECS: VideoCodec[] = ["h264", "hevc", "av1"];
  const AUTO_ORDER: Backend[] = ["nvenc", "amf", "qsv", "vaapi", "software"];
  const SIZES = [
    { label: "720p", w: 1280, h: 720 },
    { label: "1080p", w: 1920, h: 1080 },
    { label: "1440p", w: 2560, h: 1440 },
    { label: "4K", w: 3840, h: 2160 },
  ];
  const RATES = [30, 60, 120, 144, 165, 240];
  const PRESETS: { id: QualityPreset; label: string }[] = [
    { id: "low", label: "Low" },
    { id: "balanced", label: "Balanced" },
    { id: "high", label: "High" },
    { id: "very_high", label: "Very high" },
    { id: "near_lossless", label: "Near lossless" },
  ];
  type Mode = RateControl["mode"];
  const MODES: Record<Mode, string> = {
    cbr: "Constant bitrate. Never rises above the set bitrate, so file sizes are predictable, but quality drops in busy scenes.",
    vbr: "Variable bitrate. Aims for the target, rises up to the maximum in busy scenes and uses less in calm ones. The best choice for most clips.",
    cqp: "Constant quantizer. Every frame is compressed equally, whatever bitrate that takes. Lower is better quality. Files can get very large.",
    cq: "Constant quality. The encoder aims for an even perceived quality. Lower is better. An optional cap limits the bitrate.",
    crf: "Constant rate factor. Constant quality for software encoders. Lower is better.",
  };

  const probeFor = (codec: VideoCodec, b: Backend) => report?.encoders.find((e) => e.codec === codec && e.backend === b);
  const works = (codec: VideoCodec, b: Backend) => probeFor(codec, b)?.status.state === "available";
  const codecWorks = (c: VideoCodec) => AUTO_ORDER.some((b) => works(c, b));
  function whyNot(codec: VideoCodec, b: Backend): string {
    const st = probeFor(codec, b)?.status;
    return st && "reason" in st ? st.reason : "not available";
  }

  /** Encoder this draft uses; null when none works. */
  const backend = $derived<Backend | null>(
    v.encoder !== "auto" ? (works(v.codec, v.encoder) ? v.encoder : null) : (AUTO_ORDER.find((b) => works(v.codec, b)) ?? null),
  );
  const probe = $derived(backend ? probeFor(v.codec, backend) : undefined);
  /** Constant quality cannot be combined with a bitrate cap on these. */
  const noCap = $derived(backend === "software" || backend === "qsv");
  const badModes = $derived(probe?.rate_controls.filter((m) => !m.supported && m.mode !== "crf") ?? []);

  let customSize = $state(false);
  let customFps = $state(false);
  const sizeId = $derived.by(() => {
    const r = v.resolution;
    if (r.kind === "native") return "native";
    if (customSize) return "custom";
    return SIZES.find((x) => x.w === r.width && x.h === r.height)?.label ?? "custom";
  });
  const fpsCustom = $derived(customFps || !RATES.includes(v.fps));

  /** Options the previously chosen encoder had but the new one does not. */
  let cleared = $state<string | null>(null);

  function change(f: () => void, rescale = false) {
    // Presets depend on the values before the change; read them first.
    const keep = rescale ? editor.activePreset : null;
    f();
    void editor.changed(keep);
  }

  function dropUnsupported() {
    const p = probe;
    if (!p) return;
    const gone: string[] = [];
    const lists: [keyof AdvancedVideo, string, string[]][] = [
      ["preset", "preset", p.presets],
      ["tune", "tuning", p.tunes],
      ["profile", "profile", p.profiles],
      ["level", "level", p.levels],
      ["multipass", "multipass", p.multipass],
    ];
    for (const [key, label, list] of lists) {
      const value = adv[key];
      if (typeof value === "string" && !list.includes(value)) {
        gone.push(`${label} “${value}”`);
        (adv as unknown as Record<string, unknown>)[key] = null;
      }
    }
    if (adv.lookahead_frames != null && !p.advanced.lookahead) (gone.push("lookahead"), (adv.lookahead_frames = null));
    if (adv.spatial_aq != null && !p.advanced.spatial_aq) (gone.push("spatial AQ"), (adv.spatial_aq = null));
    if (adv.temporal_aq != null && !p.advanced.temporal_aq) (gone.push("temporal AQ"), (adv.temporal_aq = null));
    if (adv.b_frames && p.backend === "software") (gone.push("B-frames"), (adv.b_frames = null));
    cleared = gone.length ? `Set back to automatic, because ${BACKEND_NAMES[p.backend]} ${CODEC_NAMES[p.codec]} does not offer: ${gone.join(", ")}.` : null;
  }

  function setCodec(c: VideoCodec) {
    change(() => ((v.codec = c), dropUnsupported()), true);
  }
  function setEncoder(e: EncoderChoice) {
    change(() => ((v.encoder = e), dropUnsupported()));
  }
  function setSize(id: string) {
    const known = SIZES.find((x) => x.label === id);
    change(() => {
      customSize = id === "custom";
      if (id === "native") v.resolution = { kind: "native" };
      else if (known) v.resolution = { kind: "fixed", width: known.w, height: known.h };
      else if (v.resolution.kind === "native")
        v.resolution = { kind: "fixed", width: editor.hints?.width ?? 1920, height: editor.hints?.height ?? 1080 };
    }, true);
  }
  function setFps(n: number) {
    customFps = false;
    change(() => (v.fps = n), true);
  }

  /** Generous for this size and frame rate; only very busy scenes reach it. */
  function defaultCap(): number {
    const r = presetRc("very_high");
    return r?.mode === "vbr" ? r.max_kbps : 80000;
  }

  /** Switch mode, carrying the bitrate or quality over where that makes sense. */
  function setMode(mode: Mode) {
    const r = rc;
    if (r.mode === mode) return;
    const bal = editor.hints?.presets.find((p) => p.preset === "balanced")?.rate_control;
    const target =
      r.mode === "cbr" ? r.bitrate_kbps : r.mode === "vbr" ? r.target_kbps : bal?.mode === "vbr" ? bal.target_kbps : 25000;
    const q = r.mode === "cqp" ? r.qp : r.mode === "cq" ? r.quality : r.mode === "crf" ? r.crf : v.codec === "av1" && mode === "cqp" ? 90 : 22;
    const clamp = (range: [number, number] | undefined) => (range ? Math.min(range[1], Math.max(range[0], q)) : q);
    const next: Record<Mode, () => RateControl> = {
      cbr: () => ({ mode: "cbr", bitrate_kbps: target }),
      vbr: () => ({ mode: "vbr", target_kbps: target, max_kbps: Math.round(target * 1.5) }),
      cqp: () => ({ mode: "cqp", qp: clamp(editor.hints?.cqp) }),
      cq: () => ({ mode: "cq", quality: clamp(editor.hints?.cq), max_kbps: noCap ? undefined : defaultCap() }),
      crf: () => ({ mode: "crf", crf: clamp(editor.hints?.crf) }),
    };
    change(() => (v.rate_control = next[mode]()));
  }

  const presetRc = (id: QualityPreset) => editor.hints?.presets.find((p) => p.preset === id)?.rate_control;
  function presetValue(id: QualityPreset): string {
    const r = presetRc(id);
    return r?.mode === "vbr" ? formatMbps(r.target_kbps) : r?.mode === "cqp" ? `QP ${r.qp}` : "";
  }
  function presetUsable(id: QualityPreset): boolean {
    const mode = presetRc(id)?.mode;
    return !!mode && (probe?.rate_controls.some((m) => m.mode === mode && m.supported) ?? false);
  }

  const presetLabel = (p: string) =>
    ({ p1: "p1 (fastest)", p4: "p4 (default)", p7: "p7 (best quality, slowest)" })[p] ?? p;
  const multipassLabel = (p: string) =>
    ({ disabled: "Off", qres: "Quarter-resolution first pass", fullres: "Full-resolution first pass" })[p] ?? p;
  const tuneLabel = (p: string) =>
    ({ hq: "High quality", uhq: "Ultra high quality", ll: "Low latency", ull: "Ultra low latency" })[p] ?? p;

  const missing = $derived.by(() => {
    if (!probe) return [];
    const out: string[] = [];
    if (!probe.presets.length) out.push("presets");
    if (!probe.tunes.length) out.push("tuning");
    if (!probe.profiles.length) out.push("codec profile");
    if (!probe.levels.length) out.push("level");
    if (!probe.multipass.length) out.push("multipass");
    if (!probe.advanced.lookahead) out.push("lookahead");
    if (!probe.advanced.spatial_aq) out.push("spatial AQ");
    if (!probe.advanced.temporal_aq) out.push("temporal AQ");
    out.push("psycho-visual tuning", "minimum bitrate");
    return out;
  });

  const tri = (x: boolean | null) => (x == null ? "auto" : x ? "on" : "off");
  const fromTri = (x: string) => (x === "auto" ? null : x === "on");

  const check = $derived(editor.check);
  const tooSlow = $derived(check?.state === "works" && check.result.speed_fps < v.fps);
  const restartsReplay = $derived(
    s.replay.enabled &&
      s.replay.profile_id === d.id &&
      !!editor.original &&
      !(sameJson(editor.original.video, d.video) && sameJson(editor.original.audio, d.audio)),
  );
  const recordingNow = $derived(recording.state?.active && s.recording.profile_id === d.id);
</script>

<div class="editor" role="group" aria-label="Profile editor">
  <div class="setting">
    <div class="label"><span>Name</span></div>
    <input class="input name" class:invalid={!!editor.issueFor("name")} aria-label="Profile name" maxlength="80" bind:value={d.name} oninput={() => change(() => {})} />
  </div>
  {#if editor.issueFor("name")}<p class="field-error">{editor.issueFor("name")}</p>{/if}

  <h3>Video</h3>
  <div class="setting">
    <div class="label">
      <span>Codec</span>
      <span class="hint">
        {#if v.codec === "h264"}Plays everywhere.
        {:else}Smaller files at the same quality. Fewer apps and websites play it, and Luhave's own player may not.{/if}
      </span>
    </div>
    <div class="segmented">
      {#each CODECS as c (c)}
        <button class:active={v.codec === c} disabled={!!report && !codecWorks(c) && v.codec !== c} onclick={() => setCodec(c)}>{CODEC_NAMES[c]}</button>
      {/each}
    </div>
  </div>
  {#if report}
    {#each CODECS.filter((c) => !codecWorks(c)) as c (c)}
      <p class="hint faint">{CODEC_NAMES[c]} is unavailable: no hardware encoder on this computer supports it.</p>
    {/each}
  {/if}

  <div class="setting">
    <div class="label">
      <span>Encoder</span>
      <span class="hint">
        {#if !report}Testing the encoders on this computer…
        {:else if backend === "software"}Encodes on the processor{v.encoder === "auto" ? ", because no graphics card encoder was found" : ""}. This takes power away from the game. If clips or the game stutter, choose 720p or 30 FPS. Very busy scenes can exceed the bitrate.
        {:else if backend}Uses {BACKEND_NAMES[backend]}{v.encoder === "auto" ? ", the best one found on this computer" : ""}.
        {:else if v.encoder === "auto"}<span class="danger">No working {CODEC_NAMES[v.codec]} encoder was found.</span>
        {:else}<span class="danger">{BACKEND_NAMES[v.encoder]}: {whyNot(v.codec, v.encoder)}</span>{/if}
      </span>
    </div>
    <select class="input" aria-label="Encoder" value={v.encoder} onchange={(e) => setEncoder(e.currentTarget.value as EncoderChoice)}>
      <option value="auto">Automatic</option>
      {#each AUTO_ORDER as b (b)}
        {@const ok = works(v.codec, b)}
        <option value={b} disabled={!ok && v.encoder !== b} title={ok ? "" : whyNot(v.codec, b)}>
          {BACKEND_NAMES[b]}{ok ? "" : " (not available)"}
        </option>
      {/each}
    </select>
  </div>

  <div class="setting">
    <div class="label">
      <span>Resolution</span>
      <span class="hint">{v.resolution.kind === "native" && editor.hints ? `The display's own size, currently ${editor.hints.width}×${editor.hints.height}.` : "The screen is scaled to this size."}</span>
    </div>
    <div class="segmented">
      <button class:active={sizeId === "native"} onclick={() => setSize("native")}>Display</button>
      {#each SIZES as x (x.label)}<button class:active={sizeId === x.label} onclick={() => setSize(x.label)}>{x.label}</button>{/each}
      <button class:active={sizeId === "custom"} onclick={() => setSize("custom")}>Custom</button>
    </div>
  </div>
  {#if sizeId === "custom" && v.resolution.kind === "fixed"}
    {@const r = v.resolution}
    <div class="sub row">
      <NumberField label="Width" value={r.width} min={1} invalid={!!editor.issueFor("video.resolution")} onchange={(n) => change(() => (r.width = n), true)} />
      <span class="muted">×</span>
      <NumberField label="Height" value={r.height} min={1} invalid={!!editor.issueFor("video.resolution")} onchange={(n) => change(() => (r.height = n), true)} />
    </div>
  {/if}
  {#if editor.issueFor("video.resolution")}<p class="field-error">{editor.issueFor("video.resolution")}</p>{/if}

  <div class="setting">
    <div class="label"><span>Frame rate</span><span class="hint">Above your display's refresh rate, frames are only repeated.</span></div>
    <div class="row">
      <div class="segmented">
        {#each RATES as r (r)}<button class:active={!fpsCustom && v.fps === r} onclick={() => setFps(r)}>{r}</button>{/each}
        <button class:active={fpsCustom} onclick={() => (customFps = true)}>Custom</button>
      </div>
      {#if fpsCustom}
        <NumberField label="Frame rate" unit="FPS" value={v.fps} min={1} max={1000} onchange={(n) => change(() => (v.fps = n), true)} />
      {/if}
    </div>
  </div>

  <h3>Quality</h3>
  <div class="presets" role="group" aria-label="Quality preset">
    {#each PRESETS as p (p.id)}
      <button
        class="preset"
        class:active={editor.activePreset === p.id}
        disabled={!presetUsable(p.id)}
        onclick={() => change(() => (v.rate_control = { ...(presetRc(p.id) as RateControl) }))}
      >
        <span>{p.label}</span><span class="faint">{presetValue(p.id)}</span>
      </button>
    {/each}
  </div>
  <p class="hint faint">
    Presets fill in the values below for this resolution, frame rate and codec. A selected preset
    follows those until you change a value yourself.
  </p>
  {#if editor.hintsError}<p class="field-error">{editor.hintsError}</p>{/if}

  <div class="setting">
    <div class="label"><span>Rate control</span><span class="hint">{MODES[rc.mode]}</span></div>
    <div class="segmented">
      {#each Object.keys(MODES) as m (m)}
        {@const sup = probe?.rate_controls.find((x) => x.mode === m)}
        {#if sup?.supported || rc.mode === m}
          <button class:active={rc.mode === m} onclick={() => setMode(m as Mode)}>{m.toUpperCase()}</button>
        {/if}
      {/each}
    </div>
  </div>
  {#each badModes as m (m.mode)}
    <p class="hint faint">{m.mode.toUpperCase()} is unavailable: {m.reason}</p>
  {/each}

  {#if rc.mode === "cbr"}
    <div class="setting">
      <div class="label"><span>Bitrate</span></div>
      <NumberField label="Bitrate" unit="Mbps" scale={1000} min={1} max={4000000} slider={{ min: 1, max: 200 }} value={rc.bitrate_kbps} onchange={(n) => change(() => (rc.bitrate_kbps = n))} />
    </div>
  {:else if rc.mode === "vbr"}
    <div class="setting">
      <div class="label"><span>Target bitrate</span><span class="hint">The intended average, which decides the file size.</span></div>
      <NumberField label="Target bitrate" unit="Mbps" scale={1000} min={1} max={4000000} slider={{ min: 1, max: 200 }} value={rc.target_kbps} onchange={(n) => change(() => (rc.target_kbps = n))} />
    </div>
    <div class="setting">
      <div class="label"><span>Maximum bitrate</span><span class="hint">The limit for busy scenes. Must be at least the target.</span></div>
      <NumberField label="Maximum bitrate" unit="Mbps" scale={1000} min={1} max={4000000} slider={{ min: 1, max: 300 }} invalid={rc.max_kbps < rc.target_kbps} value={rc.max_kbps} onchange={(n) => change(() => (rc.max_kbps = n))} />
    </div>
  {:else if rc.mode === "cqp"}
    <div class="setting">
      <div class="label"><span>Quantizer (QP)</span><span class="hint">Lower is better quality and larger files.</span></div>
      <NumberField label="Quantizer" min={editor.hints?.cqp[0] ?? 0} max={editor.hints?.cqp[1] ?? 51} slider={{ min: editor.hints?.cqp[0] ?? 0, max: editor.hints?.cqp[1] ?? 51 }} value={rc.qp} onchange={(n) => change(() => (rc.qp = n))} />
    </div>
  {:else if rc.mode === "cq"}
    <div class="setting">
      <div class="label"><span>Quality (CQ)</span><span class="hint">Lower is better quality and larger files.</span></div>
      <NumberField label="Quality" min={editor.hints?.cq[0] ?? 1} max={editor.hints?.cq[1] ?? 51} slider={{ min: editor.hints?.cq[0] ?? 1, max: editor.hints?.cq[1] ?? 51 }} value={rc.quality} onchange={(n) => change(() => (rc.quality = n))} />
    </div>
    {#if !noCap || rc.max_kbps != null}
    <div class="setting">
      <div class="label"><span>Limit the bitrate</span><span class="hint">Keeps very busy scenes from producing huge files. Without a limit, files carry the codec's highest level, which some devices refuse to play.</span></div>
      <div class="row">
        {#if rc.max_kbps != null}
          <NumberField label="Bitrate limit" unit="Mbps" scale={1000} min={1} max={4000000} slider={{ min: 1, max: 300 }} value={rc.max_kbps} onchange={(n) => change(() => (rc.max_kbps = n))} />
        {/if}
        <input type="checkbox" class="switch" aria-label="Limit the bitrate" checked={rc.max_kbps != null} onchange={(e) => { const on = e.currentTarget.checked; change(() => (rc.max_kbps = on ? defaultCap() : undefined)); }} />
      </div>
    </div>
    {/if}
  {:else}
    <div class="setting">
      <div class="label"><span>CRF</span><span class="hint">Lower is better quality and larger files.</span></div>
      <NumberField label="CRF" min={editor.hints?.crf[0] ?? 0} max={editor.hints?.crf[1] ?? 63} value={rc.crf} onchange={(n) => change(() => (rc.crf = n))} />
    </div>
  {/if}
  {#if editor.issueFor("video.rate_control")}<p class="field-error">{editor.issueFor("video.rate_control")}</p>{/if}

  <h3>Audio</h3>
  <div class="setting">
    <div class="label"><span>Audio bitrate</span><span class="hint">AAC, 48 kHz stereo, per track. 160 kbps is good; above 256 the difference is hard to hear.</span></div>
    <NumberField label="Audio bitrate" unit="kbps" min={32} max={576} slider={{ min: 64, max: 320, step: 16 }} value={d.audio.bitrate_kbps} onchange={(n) => change(() => (d.audio.bitrate_kbps = n))} />
  </div>
  {#if d.audio.codec !== "aac"}
    <p class="field-error">
      This profile asks for Opus audio, which Luhave cannot record yet.
      <button class="btn" onclick={() => change(() => (d.audio.codec = "aac"))}>Use AAC</button>
    </p>
  {/if}

  {#if cleared}<p class="notice warn">{cleared}</p>{/if}

  <details>
    <summary>Advanced</summary>
    <p class="hint faint">“Automatic” leaves the choice to the encoder. Only options that {backend ? BACKEND_NAMES[backend] : "the encoder"} really has are shown.</p>

    <div class="setting">
      <div class="label">
        <span>Keyframe interval</span>
        <span class="hint">A keyframe every {Math.max(1, Math.floor((v.fps * v.keyframe_interval_ms) / 1000))} frames. Replays and trims can only start at keyframes; short intervals are more exact and cost some quality.</span>
      </div>
      <NumberField label="Keyframe interval" unit="s" scale={1000} min={100} max={60000} value={v.keyframe_interval_ms} onchange={(n) => change(() => (v.keyframe_interval_ms = n))} />
    </div>

    {#snippet choice(label: string, hint: string, key: "preset" | "tune" | "profile" | "level" | "multipass", list: string[], name: (x: string) => string)}
      {#if list.length || adv[key]}
        <div class="setting">
          <div class="label"><span>{label}</span><span class="hint">{hint}</span></div>
          <select class="input" aria-label={label} value={adv[key] ?? ""} onchange={(e) => { const x = e.currentTarget.value; change(() => (adv[key] = x || null)); }}>
            <option value="">Automatic</option>
            {#if adv[key] && !list.includes(adv[key])}<option value={adv[key]}>{adv[key]} (not offered)</option>{/if}
            {#each list as x (x)}<option value={x}>{name(x)}</option>{/each}
          </select>
        </div>
      {/if}
    {/snippet}
    {@render choice("Encoder preset", "Trades encoding speed for quality at the same bitrate.", "preset", probe?.presets ?? [], presetLabel)}
    {@render choice("Tuning", "What the encoder optimises for. Low-latency modes lower the quality and bring nothing for recordings.", "tune", probe?.tunes ?? [], tuneLabel)}
    {@render choice("Multipass", "Analyses each frame twice to spread bits better. Costs speed.", "multipass", probe?.multipass ?? [], multipassLabel)}
    {@render choice("Codec profile", "Which codec features may be used. Lower profiles play on older devices.", "profile", probe?.profiles ?? [], (x) => x)}
    {@render choice("Codec level", "Upper limits for size and bitrate that a player must support. Leave this automatic unless a device needs it.", "level", probe?.levels ?? [], (x) => x)}

    {#snippet count(label: string, hint: string, key: "b_frames" | "lookahead_frames", max: number, start: number)}
      <div class="setting">
        <div class="label"><span>{label}</span><span class="hint">{hint}</span></div>
        <div class="row">
          {#if adv[key] != null}
            <NumberField {label} min={0} {max} value={adv[key]} onchange={(n) => change(() => (adv[key] = n))} />
          {/if}
          <select class="input" aria-label={`${label} mode`} value={adv[key] == null ? "auto" : "set"} onchange={(e) => { const set = e.currentTarget.value === "set"; change(() => (adv[key] = set ? start : null)); }}>
            <option value="auto">Automatic</option>
            <option value="set">Set</option>
          </select>
        </div>
      </div>
    {/snippet}
    {#if backend !== "software" || adv.b_frames != null}
    {@render count("B-frames", "Frames predicted from both sides: better quality per bit. 0 turns them off.", "b_frames", 16, 2)}
    {/if}
    {#if probe?.advanced.lookahead}
      {@render count("Lookahead", "Frames examined ahead of time to plan the bitrate. 0 turns it off. Uses more video memory.", "lookahead_frames", 250, 16)}
    {/if}

    {#snippet toggle(label: string, hint: string, key: "spatial_aq" | "temporal_aq")}
      <div class="setting">
        <div class="label"><span>{label}</span><span class="hint">{hint}</span></div>
        <select class="input" aria-label={label} value={tri(adv[key])} onchange={(e) => { const x = fromTri(e.currentTarget.value); change(() => (adv[key] = x)); }}>
          <option value="auto">Automatic</option>
          <option value="on">On</option>
          <option value="off">Off</option>
        </select>
      </div>
    {/snippet}
    {#if probe?.advanced.spatial_aq}
      {@render toggle("Spatial AQ", "Adaptive quantization within a frame: spends more bits on flat areas, where blocks are easy to see.", "spatial_aq")}
    {/if}
    {#if probe?.advanced.temporal_aq}
      {@render toggle("Temporal AQ", "Adaptive quantization over time: spends more bits on parts of the picture that stay still.", "temporal_aq")}
    {/if}
    {#if probe}<p class="hint faint">Not offered by {BACKEND_NAMES[probe.backend]} {CODEC_NAMES[probe.codec]}: {missing.join(", ")}.</p>{/if}
  </details>

  <div class="estimate"><SizeEstimates profile={d} {tracks} /></div>

  <div class="result" aria-live="polite">
    {#if editor.checking || !check}
      <span class="badge"><span class="dot"></span>Testing these settings…</span>
    {:else if check.state === "works"}
      <span class="badge"><span class="dot" class:ok={!tooSlow} class:slow={tooSlow}></span>{tooSlow ? "Too slow on this computer" : "Works on this computer"}</span>
      <p class="hint">
        {BACKEND_NAMES[check.backend]} {CODEC_NAMES[v.codec]} accepted these settings at {check.width}×{check.height} and encoded a test at {check.result.speed_fps} FPS.
      </p>
      {#if tooSlow}
        <p class="hint warn-text">That is slower than {v.fps} FPS, so recordings would drop frames. Try {check.backend === "software" ? "" : "a faster preset, "}a smaller resolution or a lower frame rate.</p>
      {/if}
      {#if !tooSlow && check.backend === "software" && check.result.speed_fps < v.fps * 2}
        <p class="hint warn-text">That leaves little room for a game running at the same time. Try 720p or 30 FPS.</p>
      {/if}
      {#each check.result.warnings as w (w)}<p class="hint warn-text">The encoder reported: {w}</p>{/each}
    {:else if check.state === "failed"}
      <span class="badge"><span class="dot bad"></span>Does not work on this computer</span>
      <p class="hint danger selectable">{check.reason}</p>
    {:else if check.state === "invalid"}
      <span class="badge"><span class="dot bad"></span>Some values need fixing</span>
      {#each check.issues as i (i.field + i.message)}<p class="hint danger">{i.message}</p>{/each}
    {/if}
  </div>

  {#if restartsReplay}<p class="hint warn-text">The replay buffer uses this profile. Saving restarts it, and what it holds now is lost.</p>{/if}
  {#if recordingNow}<p class="hint faint">The current recording keeps its settings. Changes apply to the next one.</p>{/if}
  {#if editor.message?.error}<p class="field-error">{editor.message.text}</p>{/if}

  <div class="actions row">
    <button class="btn primary" disabled={editor.saving || !editor.dirty || check?.state === "invalid"} onclick={() => editor.save()}>
      {check?.state === "failed" && !editor.checking ? "Save anyway" : "Save profile"}
    </button>
    <button class="btn" disabled={editor.saving} onclick={() => editor.close()}>{editor.dirty ? "Discard changes" : "Close"}</button>
  </div>
</div>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .editor .setting {
    padding: var(--space-2) 0;
    border-top: 0;
  }
  .setting .label {
    flex: 1 1 200px;
  }
  h3 {
    margin-top: var(--space-3);
    padding-top: var(--space-3);
    border-top: 1px solid var(--border);
  }
  .name {
    width: 320px;
  }
  .sub {
    justify-content: flex-end;
  }
  .hint {
    font-size: var(--fs-s);
  }
  .danger {
    color: var(--danger);
  }
  .warn-text {
    color: var(--warning);
  }
  .segmented button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .presets {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: var(--space-2);
  }
  .preset {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-s);
    border: 1px solid var(--border);
    background: var(--surface-2);
    cursor: pointer;
  }
  .preset span:last-child {
    font-size: var(--fs-s);
  }
  .preset:hover:not(:disabled) {
    background: var(--surface-3);
  }
  .preset.active {
    border-color: var(--accent);
  }
  .preset:disabled {
    opacity: 0.45;
    cursor: default;
  }
  details {
    margin-top: var(--space-3);
    padding-top: var(--space-3);
    border-top: 1px solid var(--border);
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  .estimate,
  .result {
    margin-top: var(--space-3);
    padding-top: var(--space-3);
    border-top: 1px solid var(--border);
  }
  .result {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-2);
  }
  .dot.slow {
    background: var(--warning);
  }
  .dot.bad {
    background: var(--danger);
  }
  .actions {
    margin-top: var(--space-2);
  }
</style>
