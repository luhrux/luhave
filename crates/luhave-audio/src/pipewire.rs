//! Sound on Linux, through PipeWire: what an output device plays, or a microphone. PipeWire converts
//! to 48 kHz float stereo. Systems that still use PulseAudio are not supported: screens are shared
//! through PipeWire anyway.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use luhave_core::clock::Clock;
use pipewire as pw;
use pw::loop_::Timeout;
use pw::properties::properties;
use pw::spa::param::ParamType;
use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pw::spa::pod::{self, Pod, Value};
use pw::spa::utils::{Direction, SpaTypes};
use pw::stream::{StreamFlags, StreamState};
use pw::types::ObjectType;

use crate::timeline::{RATE, SampleTimeline, sample_index};
use crate::{Device, SourceKind, SourceStatus};

type Error = Box<dyn std::error::Error>;

/// How long PipeWire may take to connect a source before that counts as an error.
const CONNECT: Duration = Duration::from_secs(3);

/// What to capture.
#[derive(Debug, Clone)]
pub enum Input {
    /// Everything played on an output device. `None` = the default one, also when that changes.
    System { device: Option<String> },
    /// A recording device. `None` = the default one, also when that changes.
    Microphone { device: Option<String> },
    /// The program with this process id, and what it started.
    Game { pid: Arc<AtomicU32> },
}

impl Input {
    pub fn kind(&self) -> SourceKind {
        match self {
            Self::System { .. } => SourceKind::SystemLoopback,
            Self::Microphone { .. } => SourceKind::Microphone,
            Self::Game { .. } => SourceKind::Game,
        }
    }
}

pub struct AudioSource {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AudioSource {
    /// Start capturing `input` into `timeline`. Errors (no device, device unplugged) are
    /// reported through `status`; the source keeps retrying until stopped.
    pub fn start(
        input: Input,
        clock: Clock,
        timeline: Arc<Mutex<SampleTimeline>>,
        status: Arc<Mutex<SourceStatus>>,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let handle = std::thread::Builder::new()
            .name(format!("luhave-audio-{}", input.kind().name()))
            .spawn(move || run(&input, clock, timeline, &status, &thread_stop))?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for AudioSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn set_status(status: &Mutex<SourceStatus>, s: SourceStatus) {
    *status.lock().unwrap_or_else(|p| p.into_inner()) = s;
}

fn run(
    input: &Input,
    clock: Clock,
    timeline: Arc<Mutex<SampleTimeline>>,
    status: &Mutex<SourceStatus>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::Relaxed) {
        if let Err(e) = capture(input, clock, timeline.clone(), status, stop) {
            let msg = e.to_string();
            tracing::warn!(source = input.kind().name(), error = %msg, "audio capture error; retrying");
            set_status(status, SourceStatus::Error(msg));
            // Retry (device unplugged / no device yet / PipeWire restarted).
            for _ in 0..20 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    set_status(status, SourceStatus::Stopped);
}

/// Puts blocks right behind each other on the timeline. Their times shake a little, and the sound
/// card's clock is not exactly the computer's.
#[derive(Default)]
struct Align {
    next: Option<i64>,
}

/// Further off than this, sound is really missing (or PipeWire was suspended).
const JUMP: i64 = RATE / 50;
/// Further off than this, one sample per block is left out or repeated.
const DRIFT: i64 = RATE / 1000;

impl Align {
    /// Where to write a block that should start at `start`.
    fn place(&mut self, start: i64, left: &mut Vec<f32>, right: &mut Vec<f32>) -> i64 {
        let at = match self.next {
            Some(n) if (start - n).abs() <= JUMP => {
                if start - n > DRIFT {
                    left.extend(left.last().copied());
                    right.extend(right.last().copied());
                } else if n - start > DRIFT {
                    left.pop();
                    right.pop();
                }
                n
            }
            _ => start,
        };
        self.next = Some(at + left.len() as i64);
        at
    }
}

struct Capture {
    clock: Clock,
    timeline: Arc<Mutex<SampleTimeline>>,
    align: Align,
    left: Vec<f32>,
    right: Vec<f32>,
    streaming: Rc<Cell<bool>>,
    failed: Rc<RefCell<Option<String>>>,
}

fn capture(
    input: &Input,
    clock: Clock,
    timeline: Arc<Mutex<SampleTimeline>>,
    status: &Mutex<SourceStatus>,
    stop: &AtomicBool,
) -> Result<(), Error> {
    let kind = input.kind();
    let wanted = match input {
        Input::System { device } | Input::Microphone { device } => device.as_deref(),
        Input::Game { .. } => {
            return Err("Recording only the game's sound is not available on Linux yet.".into());
        }
    };
    if let Some(name) = wanted {
        // Otherwise PipeWire would take the default device instead.
        let (outputs, inputs) = devices()?;
        let list = if kind == SourceKind::Microphone {
            inputs
        } else {
            outputs
        };
        if !list.iter().any(|d| d.id == name) {
            return Err("The chosen device is not connected.".into());
        }
    }

    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None).map_err(no_pipewire)?;
    let failed: Rc<RefCell<Option<String>>> = Rc::default();
    let f = failed.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _, res, message| {
            tracing::warn!(id, res, message, "PipeWire error");
            if id == pw::core::PW_ID_CORE {
                *f.borrow_mut() = Some(message.to_owned());
            }
        })
        .register();

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Production",
        // Small blocks, so that the sound is there when the mixer wants it.
        "node.latency" => "480/48000",
    };
    if kind == SourceKind::SystemLoopback {
        props.insert("stream.capture.sink", "true");
    }
    let mut flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS;
    if let Some(name) = wanted {
        props.insert("target.object", name);
        props.insert("node.dont-fallback", "true");
        props.insert("node.dont-reconnect", "true");
        flags |= StreamFlags::DONT_RECONNECT;
    }
    let streaming: Rc<Cell<bool>> = Rc::default();
    let stream = pw::stream::StreamRc::new(core, &format!("Luhave {}", kind.name()), props)?;
    let _listener = stream
        .add_local_listener_with_user_data(Capture {
            clock,
            timeline,
            align: Align::default(),
            left: Vec::new(),
            right: Vec::new(),
            streaming: streaming.clone(),
            failed: failed.clone(),
        })
        .state_changed(|_, c, _, new| {
            c.streaming.set(new == StreamState::Streaming);
            match new {
                StreamState::Error(e) => *c.failed.borrow_mut() = Some(e),
                StreamState::Unconnected => {
                    *c.failed.borrow_mut() = Some("The device was disconnected.".into());
                }
                _ => {}
            }
        })
        .process(|stream, c| {
            while let Some(mut buffer) = stream.dequeue_buffer() {
                let Some(data) = buffer.datas_mut().first_mut() else {
                    continue;
                };
                let (offset, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
                let Some(bytes) = data.data().and_then(|d| d.get(offset..offset + size)) else {
                    continue;
                };
                c.left.clear();
                c.right.clear();
                for f in bytes.as_chunks::<8>().0 {
                    c.left.push(f32::from_le_bytes([f[0], f[1], f[2], f[3]]));
                    c.right.push(f32::from_le_bytes([f[4], f[5], f[6], f[7]]));
                }
                if c.left.is_empty() {
                    continue;
                }
                // The block ends when this round of PipeWire's clock began.
                let end = match stream.time() {
                    Ok(t) if t.now() > 0 => c.clock.micros_from_qpc_100ns(t.now() / 100),
                    _ => c.clock.now_micros(),
                };
                let start = sample_index(end) - c.left.len() as i64;
                let at = c.align.place(start, &mut c.left, &mut c.right);
                c.timeline
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .write(at, &c.left, &c.right);
            }
        })
        .register()?;

    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(RATE as u32);
    info.set_channels(2);
    let mut position = [0; pw::spa::param::audio::MAX_CHANNELS];
    position[0] = pw::spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = pw::spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let format = pod::serialize::PodSerializer::serialize(
        Cursor::new(Vec::new()),
        &Value::Object(pod::Object {
            type_: SpaTypes::ObjectParamFormat.as_raw(),
            id: ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        }),
    )
    .map_err(|e| format!("{e:?}"))?
    .0
    .into_inner();
    let mut params: Vec<&Pod> = Pod::from_bytes(&format).into_iter().collect();
    stream.connect(Direction::Input, None, flags, &mut params)?;

    let mut not_streaming_since = Some(Instant::now());
    while !stop.load(Ordering::Relaxed) {
        main_loop
            .loop_()
            .iterate(Timeout::Finite(Duration::from_millis(100)));
        if let Some(e) = failed.borrow_mut().take() {
            return Err(e.into());
        }
        if streaming.get() {
            if not_streaming_since.take().is_some() {
                tracing::info!(source = kind.name(), "audio capture started");
                set_status(status, SourceStatus::Running);
            }
        } else if not_streaming_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            > CONNECT
        {
            return Err(match kind {
                _ if wanted.is_some() => "The chosen device is not connected.",
                SourceKind::Microphone => "No microphone found.",
                _ => "No speakers or headphones found.",
            }
            .into());
        }
    }
    Ok(())
}

fn no_pipewire(e: pw::Error) -> Error {
    tracing::warn!(error = %e, "cannot connect to PipeWire");
    "PipeWire is not running. Luhave records sound and picture through it.".into()
}

/// Short sound that says how a shortcut went; plays by itself.
pub fn feedback_sound(good: bool) {
    let spawned = std::thread::Builder::new()
        .name("luhave-beep".into())
        .spawn(move || {
            if let Err(e) = play(tones(good)) {
                tracing::debug!(error = %e, "feedback sound");
            }
        });
    if let Err(e) = spawned {
        tracing::debug!(error = %e, "feedback sound");
    }
}

/// Up for good, down for bad. One channel.
fn tones(good: bool) -> Vec<f32> {
    let notes = if good { [660.0, 880.0] } else { [330.0, 220.0] };
    let len = RATE as usize / 10;
    notes
        .iter()
        .flat_map(|hz| {
            (0..len).map(move |i| {
                let t = i as f32 / RATE as f32;
                // Fades in and out, or it would click.
                let fade = (i.min(len - i) as f32 / (len as f32 / 5.0)).min(1.0);
                (t * hz * std::f32::consts::TAU).sin() * fade * 0.2
            })
        })
        .collect()
}

fn play(sound: Vec<f32>) -> Result<(), Error> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None).map_err(no_pipewire)?;
    let props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Playback",
        *pw::keys::MEDIA_ROLE => "Notification",
    };
    let stream = pw::stream::StreamRc::new(core, "Luhave", props)?;
    let length = Duration::from_secs_f64(sound.len() as f64 / RATE as f64);
    let _listener = stream
        .add_local_listener_with_user_data(0usize)
        .process(move |stream, at| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let frame = size_of::<f32>();
            let mut filled = 0;
            if let Some(out) = data.data() {
                for (o, v) in out
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(sound.iter().skip(*at).chain(std::iter::repeat(&0.0)))
                {
                    *o = v.to_le_bytes();
                    filled += 1;
                }
            }
            *at += filled;
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = frame as i32;
            *chunk.size_mut() = (filled * frame) as u32;
        })
        .register()?;
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(RATE as u32);
    info.set_channels(1);
    let format = Value::Object(pod::Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    });
    let bytes = pod::serialize::PodSerializer::serialize(Cursor::new(Vec::new()), &format)
        .map_err(|e| format!("{e:?}"))?
        .0
        .into_inner();
    let mut params: Vec<&Pod> = Pod::from_bytes(&bytes).into_iter().collect();
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    let end = Instant::now() + length + Duration::from_millis(400);
    while Instant::now() < end {
        main_loop
            .loop_()
            .iterate(Timeout::Finite(Duration::from_millis(50)));
    }
    Ok(())
}

/// Connected output and recording devices.
pub fn devices() -> Result<(Vec<Device>, Vec<Device>), String> {
    list().map_err(|e| format!("Could not list the sound devices: {e}"))
}

#[derive(Default)]
struct Found {
    outputs: Vec<Device>,
    inputs: Vec<Device>,
    /// `default.audio.sink` and `default.audio.source`.
    defaults: HashMap<String, String>,
    /// Keeps PipeWire's answers coming.
    metadata: Vec<(pw::metadata::Metadata, pw::metadata::MetadataListener)>,
}

fn list() -> Result<(Vec<Device>, Vec<Device>), Error> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None).map_err(no_pipewire)?;
    let registry = core.get_registry_rc()?;
    let found: Rc<RefCell<Found>> = Rc::default();

    let done: Rc<Cell<Option<i32>>> = Rc::default();
    let d = done.clone();
    let _core_listener = core
        .add_listener_local()
        .done(move |_, seq| d.set(Some(seq.seq())))
        .register();
    let (f, r) = (found.clone(), registry.downgrade());
    let _registry_listener = registry
        .add_listener_local()
        .global(move |g| {
            let Some(props) = g.props else { return };
            match g.type_ {
                ObjectType::Node => {
                    let Some(id) = props.get("node.name") else {
                        return;
                    };
                    let device = Device {
                        id: id.to_owned(),
                        name: ["node.description", "node.nick"]
                            .iter()
                            .find_map(|k| props.get(k))
                            .unwrap_or(id)
                            .to_owned(),
                        default: false,
                    };
                    match props.get("media.class") {
                        Some("Audio/Sink") => f.borrow_mut().outputs.push(device),
                        Some("Audio/Source" | "Audio/Source/Virtual") => {
                            f.borrow_mut().inputs.push(device);
                        }
                        _ => {}
                    }
                }
                ObjectType::Metadata if props.get("metadata.name") == Some("default") => {
                    let Some(m) = r
                        .upgrade()
                        .and_then(|r| r.bind::<pw::metadata::Metadata, _>(g).ok())
                    else {
                        return;
                    };
                    let weak = Rc::downgrade(&f);
                    let listener = m
                        .add_listener_local()
                        .property(move |_, key, _, value| {
                            if let (Some(f), Some(k), Some(v)) = (weak.upgrade(), key, value)
                                && let Some(name) = default_name(v)
                            {
                                f.borrow_mut().defaults.insert(k.to_owned(), name);
                            }
                            0
                        })
                        .register();
                    f.borrow_mut().metadata.push((m, listener));
                }
                _ => {}
            }
        })
        .register();

    // The first round brings the objects, the second what the metadata says.
    let end = Instant::now() + Duration::from_secs(2);
    for _ in 0..2 {
        let seq = core.sync(0)?.seq();
        while done.get() != Some(seq) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("PipeWire does not answer.".into());
            }
            main_loop.loop_().iterate(Timeout::Finite(left));
        }
    }
    let mut f = found.borrow_mut();
    f.metadata.clear();
    let mark = |mut list: Vec<Device>, default: Option<&String>| {
        for d in &mut list {
            d.default = Some(&d.id) == default;
        }
        list
    };
    let (outputs, inputs) = (
        std::mem::take(&mut f.outputs),
        std::mem::take(&mut f.inputs),
    );
    Ok((
        mark(outputs, f.defaults.get("default.audio.sink")),
        mark(inputs, f.defaults.get("default.audio.source")),
    ))
}

/// The name in `{"name":"…"}`. Node names contain nothing that JSON would escape.
fn default_name(json: &str) -> Option<String> {
    let rest = json.split_once("\"name\"")?.1.split_once(':')?.1;
    Some(rest.split('"').nth(1)?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_default_device() {
        assert_eq!(
            default_name(r#"{ "name": "alsa_output.pci-0000_01" }"#).as_deref(),
            Some("alsa_output.pci-0000_01")
        );
        assert_eq!(default_name("{}"), None);
    }

    #[test]
    fn blocks_follow_each_other() {
        let mut a = Align::default();
        let mut place = |start: i64, n: usize| {
            let (mut l, mut r) = (vec![1.0; n], vec![1.0; n]);
            (a.place(start, &mut l, &mut r), l.len())
        };
        assert_eq!(place(1000, 480), (1000, 480));
        // Small errors do not matter, …
        assert_eq!(place(1483, 480), (1480, 480));
        assert_eq!(place(1955, 480), (1960, 480));
        // … growing ones are made up for a sample at a time, …
        assert_eq!(place(2440 + 60, 480), (2440, 481));
        assert_eq!(place(2921 - 60, 480), (2921, 479));
        // … and after a real gap the time counts.
        assert_eq!(place(9000, 480), (9000, 480));
    }
}
