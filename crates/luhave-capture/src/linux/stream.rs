//! A shared screen's pictures, from PipeWire.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::Cursor;
use std::mem::size_of;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::loop_::Timeout;
use pw::properties::properties;
use pw::spa::param::ParamType;
use pw::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::{self, Pod, PropertyFlags, Value, object, property};
use pw::spa::sys as spa;
use pw::spa::utils::{Direction, Fraction, Rectangle, SpaTypes};
use pw::stream::{StreamFlags, StreamState};

use super::portal::Session;
use super::{Device, Picture, PixelOrder};
use crate::{CaptureError, Result};

/// How long a desktop may take to send the first picture.
const FIRST_PICTURE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
pub struct CaptureOptions {
    /// Decided for the whole shared screen, when it is shared.
    pub capture_cursor: bool,
    /// Leave out pictures that come faster than this. The newest one is never left out.
    pub min_update_interval_100ns: Option<i64>,
}

type OnPicture = Box<dyn Fn(&Picture<'_>, i64) + Send + Sync>;

enum Command {
    Subscribe {
        id: u64,
        interval: Option<Duration>,
        on_picture: OnPicture,
    },
    Unsubscribe(u64),
    Quit,
}

/// A screen or window that the desktop shares with Luhave. Sharing ends with the last clone.
#[derive(Clone)]
pub struct Target(Arc<Inner>);

struct Inner {
    commands: pw::channel::Sender<Command>,
    thread: Option<JoinHandle<()>>,
    status: Arc<Status>,
    next_id: AtomicU64,
    /// Ends the sharing when dropped, after the thread.
    _session: Option<Session>,
}

#[derive(Default)]
struct Status {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    size: Option<(u32, u32)>,
    /// Why there are no more pictures.
    ended: Option<String>,
}

impl Status {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn end(&self, why: impl Into<String>) {
        let mut s = self.lock();
        if s.ended.is_none() {
            let why = why.into();
            tracing::info!(why, "the shared screen is gone");
            s.ended = Some(why);
        }
        self.changed.notify_all();
    }
}

/// Where the pictures come from.
pub(super) enum Source {
    /// A node of the PipeWire connection that the desktop handed out.
    Shared(OwnedFd, u32),
    /// The name of any video source of the user's PipeWire.
    Named(String),
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Target({:p}, {:?})", self.0, self.0.status.lock().size)
    }
}

impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Target {
    /// A PipeWire video source by its node name, without asking the desktop (for tests).
    pub fn from_node_name(name: &str) -> Result<Self> {
        Self::open(Source::Named(name.to_owned()), None)
    }

    /// Connect and wait for the first picture.
    pub(super) fn open(source: Source, session: Option<Session>) -> Result<Self> {
        let (commands, receiver) = pw::channel::channel();
        let status = Arc::new(Status::default());
        let s = status.clone();
        let thread = std::thread::Builder::new()
            .name("luhave-screen".into())
            .spawn(move || {
                let why = match run(source, receiver, &s) {
                    Ok(()) => "closed".to_owned(),
                    Err(e) => format!("PipeWire: {e}"),
                };
                s.end(why);
            })
            .map_err(CaptureError::io("starting a thread"))?;
        let target = Self(Arc::new(Inner {
            commands,
            thread: Some(thread),
            status,
            next_id: AtomicU64::new(0),
            _session: session,
        }));
        target.wait_for_size()?;
        Ok(target)
    }

    fn wait_for_size(&self) -> Result<(u32, u32)> {
        let status = &self.0.status;
        let (s, _) = status
            .changed
            .wait_timeout_while(status.lock(), FIRST_PICTURE, |s| {
                s.size.is_none() && s.ended.is_none()
            })
            .unwrap_or_else(|p| p.into_inner());
        match (&s.ended, s.size) {
            (Some(why), _) => Err(CaptureError::Unsupported(why.clone())),
            (None, Some(size)) => Ok(size),
            (None, None) => Err(CaptureError::Unsupported(
                "the desktop shared the screen but sent no picture".into(),
            )),
        }
    }

    /// Whether it is still shared. The user can end that at any time.
    pub fn exists(&self) -> bool {
        self.0.status.lock().ended.is_none()
    }

    /// For when the desktop says that the sharing has ended.
    pub(super) fn ended_by_desktop(&self) -> impl FnOnce() + Send + 'static {
        let status = Arc::downgrade(&self.0.status);
        move || {
            if let Some(s) = status.upgrade() {
                s.end("the desktop stopped sharing the screen");
            }
        }
    }

    /// Size of the pictures in pixels.
    pub fn capture_size(&self) -> Result<(u32, u32)> {
        self.wait_for_size()
    }

    /// Call `f` with the current picture.
    pub fn picture<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Picture<'_>) -> R + Send + 'static,
    ) -> Result<R> {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let f = Mutex::new(Some(f));
        let options = CaptureOptions {
            capture_cursor: true,
            min_update_interval_100ns: None,
        };
        let _capture = DisplayCapture::start(&Device, self.clone(), options, move |p, _| {
            let f = f.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(f) = f {
                let _ = send.send(f(p));
            }
        })?;
        receive
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| CaptureError::Unsupported("the desktop sent no picture".into()))
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Delivers a target's pictures. Dropping it stops that.
pub struct DisplayCapture {
    target: Target,
    id: u64,
}

impl DisplayCapture {
    /// `on_picture(picture, time)` gets the current picture right away and then every new one, on
    /// the target's thread: PipeWire has to wait while it runs. The time is in 100 ns units of the
    /// system clock.
    pub fn start<F>(
        _device: &Device,
        target: Target,
        options: CaptureOptions,
        on_picture: F,
    ) -> Result<Self>
    where
        F: Fn(&Picture<'_>, i64) + Send + Sync + 'static,
    {
        let id = target.0.next_id.fetch_add(1, Ordering::Relaxed);
        let interval = options
            .min_update_interval_100ns
            .and_then(|t| u64::try_from(t).ok())
            .map(|t| Duration::from_nanos(t * 100));
        target
            .0
            .commands
            .send(Command::Subscribe {
                id,
                interval,
                on_picture: Box::new(on_picture),
            })
            .map_err(|_| CaptureError::Unsupported("the screen is not shared any more".into()))?;
        Ok(Self { target, id })
    }
}

impl Drop for DisplayCapture {
    fn drop(&mut self) {
        let _ = self.target.0.commands.send(Command::Unsubscribe(self.id));
    }
}

/// One receiver of the pictures.
struct Subscriber {
    id: u64,
    interval: Option<Duration>,
    on_picture: OnPicture,
    /// Has not seen the current picture yet.
    pending: bool,
    /// When the next picture is due.
    due: Instant,
}

/// Shared by PipeWire's callbacks and the loop, all on one thread.
struct Screen {
    /// The buffer with the current picture. It is kept until there is a newer one, because a still
    /// screen sends nothing and new subscribers need something to start with.
    current: Cell<*mut pw::sys::pw_buffer>,
    format: Cell<Option<(PixelOrder, (u32, u32))>>,
    fresh: Cell<bool>,
    failed: RefCell<Option<String>>,
}

impl Screen {
    /// The current picture, as far as its buffer is valid.
    fn picture(&self) -> Option<Picture<'_>> {
        let (order, (width, height)) = self.format.get()?;
        let buffer = self.current.get();
        if buffer.is_null() {
            return None;
        }
        // SAFETY: the buffer is dequeued and has not been removed (that clears `current`), so
        // PipeWire leaves it and its mapped memory alone. All sizes are checked against the memory.
        unsafe {
            let b = (*buffer).buffer;
            if b.is_null() || (*b).n_datas == 0 || (*b).datas.is_null() {
                return None;
            }
            let d = &*(*b).datas;
            if d.data.is_null() || d.chunk.is_null() {
                return None;
            }
            let c = &*d.chunk;
            let stride = usize::try_from(c.stride).ok().filter(|s| *s > 0);
            let stride = stride.unwrap_or(width as usize * 4);
            // A shared window can be smaller than the picture it is in.
            let (mut x, mut y, mut w, mut h) = (0, 0, width, height);
            let crop = spa::spa_buffer_find_meta_data(
                b,
                spa::SPA_META_VideoCrop,
                size_of::<spa::spa_meta_region>(),
            )
            .cast::<spa::spa_meta_region>();
            if !crop.is_null() {
                let r = (*crop).region;
                let (cx, cy) = (r.position.x.max(0) as u32, r.position.y.max(0) as u32);
                if r.size.width > 0
                    && r.size.height > 0
                    && cx.saturating_add(r.size.width) <= width
                    && cy.saturating_add(r.size.height) <= height
                {
                    (x, y, w, h) = (cx, cy, r.size.width, r.size.height);
                }
            }
            let first = c.offset as usize + y as usize * stride + x as usize * 4;
            let len = stride * (h as usize).checked_sub(1)? + w as usize * 4;
            if w == 0 || (x + w) as usize * 4 > stride || first + len > d.maxsize as usize {
                return None;
            }
            Some(Picture {
                data: std::slice::from_raw_parts(d.data.cast::<u8>().add(first), len),
                stride,
                size: (w, h),
                order,
            })
        }
    }
}

fn run(
    source: Source,
    receiver: pw::channel::Receiver<Command>,
    status: &Status,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let commands: Rc<RefCell<Vec<Command>>> = Rc::default();
    let inbox = commands.clone();
    let _receiver = receiver.attach(main_loop.loop_(), move |c| inbox.borrow_mut().push(c));

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
        // Never go on with another source, such as a webcam, when this one is gone.
        "node.dont-reconnect" => "true",
    };
    let (core, node) = match source {
        Source::Shared(fd, node) => (context.connect_fd_rc(fd, None)?, Some(node)),
        Source::Named(name) => {
            props.insert("target.object", name);
            (context.connect_rc(None)?, None)
        }
    };
    let screen = Rc::new(Screen {
        current: Cell::new(std::ptr::null_mut()),
        format: Cell::new(None),
        fresh: Cell::new(false),
        failed: RefCell::new(None),
    });
    let s = screen.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _, res, message| {
            tracing::warn!(id, res, message, "PipeWire error");
            if id == pw::core::PW_ID_CORE {
                *s.failed.borrow_mut() = Some(message.to_owned());
            }
        })
        .register();

    let stream = pw::stream::StreamRc::new(core, "Luhave", props)?;
    let _listener = stream
        .add_local_listener_with_user_data(screen.clone())
        .state_changed(|_, s, old, new| {
            tracing::debug!(?old, ?new, "screen stream");
            match new {
                StreamState::Error(e) => *s.failed.borrow_mut() = Some(e),
                StreamState::Unconnected => {
                    *s.failed.borrow_mut() = Some("the screen is not shared any more".into());
                }
                _ => {}
            }
        })
        .param_changed(|stream, s, id, param| {
            let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) else {
                return;
            };
            let mut info = VideoInfoRaw::new();
            if info.parse(param).is_err() {
                return;
            }
            let order = match info.format() {
                VideoFormat::BGRx | VideoFormat::BGRA => PixelOrder::Bgrx,
                _ => PixelOrder::Rgbx,
            };
            let size = (info.size().width, info.size().height);
            tracing::info!(format = ?info.format(), ?size, "shared screen");
            s.format.set(Some((order, size)));
            let wanted = [buffers_param(), crop_param()].map(pod_bytes);
            let mut pods: Vec<&Pod> = wanted.iter().filter_map(|b| Pod::from_bytes(b)).collect();
            if let Err(e) = stream.update_params(&mut pods) {
                tracing::warn!(error = %e, "could not choose the kind of memory");
            }
        })
        .remove_buffer(|_, s, buffer| {
            if s.current.get() == buffer {
                s.current.set(std::ptr::null_mut());
            }
        })
        .process(|stream, s| {
            loop {
                // SAFETY: buffers are given back below, all but the newest.
                let next = unsafe { stream.dequeue_raw_buffer() };
                if next.is_null() {
                    break;
                }
                if !has_picture(next) {
                    // Only news about the mouse pointer.
                    // SAFETY: just taken from this stream.
                    unsafe { stream.queue_raw_buffer(next) };
                    continue;
                }
                let old = s.current.replace(next);
                if !old.is_null() {
                    // SAFETY: taken from this stream earlier and not removed since.
                    unsafe { stream.queue_raw_buffer(old) };
                }
                s.fresh.set(true);
            }
        })
        .register()?;

    let format = pod_bytes(format_param());
    let mut params: Vec<&Pod> = Pod::from_bytes(&format).into_iter().collect();
    stream.connect(
        Direction::Input,
        node,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::DONT_RECONNECT,
        &mut params,
    )?;

    let mut subscribers: Vec<Subscriber> = Vec::new();
    let mut known_size = None;
    loop {
        let wait = subscribers
            .iter()
            .filter(|s| s.pending && !screen.current.get().is_null())
            .map(|s| s.due.saturating_duration_since(Instant::now()))
            .min()
            // PipeWire waits in whole milliseconds; waking up too early would mean spinning.
            .map_or(Timeout::Infinite, |d| {
                Timeout::Finite(Duration::from_millis(d.as_micros().div_ceil(1000) as u64))
            });
        main_loop.loop_().iterate(wait);
        for c in commands.borrow_mut().drain(..) {
            match c {
                Command::Subscribe {
                    id,
                    interval,
                    on_picture,
                } => subscribers.push(Subscriber {
                    id,
                    interval,
                    on_picture,
                    pending: true,
                    due: Instant::now(),
                }),
                Command::Unsubscribe(id) => subscribers.retain(|s| s.id != id),
                Command::Quit => return Ok(()),
            }
        }
        if let Some(e) = screen.failed.take() {
            return Err(e.into());
        }
        if screen.fresh.take() {
            subscribers.iter_mut().for_each(|s| s.pending = true);
        }
        let Some(picture) = screen.picture() else {
            // Nothing to wait for, until PipeWire sends something usable.
            subscribers.iter_mut().for_each(|s| s.due = Instant::now());
            if !screen.current.get().is_null() {
                tracing::warn!("the desktop sent a picture that cannot be read");
                let unusable = screen.current.replace(std::ptr::null_mut());
                // SAFETY: taken from this stream and not removed since.
                unsafe { stream.queue_raw_buffer(unusable) };
            }
            continue;
        };
        if known_size != Some(picture.size) {
            known_size = Some(picture.size);
            status.lock().size = known_size;
            status.changed.notify_all();
        }
        let now = Instant::now();
        let time = luhave_core::clock::qpc_100ns();
        for s in subscribers.iter_mut().filter(|s| s.pending) {
            if let Some(interval) = s.interval {
                // Half a millisecond early is in time: pictures do not come perfectly evenly.
                if now + Duration::from_micros(500) < s.due {
                    continue;
                }
                // Keep the rhythm, but do not catch up after a pause.
                s.due = (s.due + interval).max(now);
            }
            s.pending = false;
            (s.on_picture)(&picture, time);
        }
    }
}

/// Some desktops send buffers that only say where the mouse pointer is.
fn has_picture(buffer: *mut pw::sys::pw_buffer) -> bool {
    // SAFETY: a buffer just dequeued; every pointer is checked.
    unsafe {
        let b = (*buffer).buffer;
        if b.is_null() || (*b).n_datas == 0 || (*b).datas.is_null() {
            return false;
        }
        let d = &*(*b).datas;
        !d.data.is_null()
            && !d.chunk.is_null()
            && (*d.chunk).size > 0
            && (*d.chunk).flags & spa::SPA_CHUNK_FLAG_CORRUPTED as i32 == 0
    }
}

fn pod_bytes(object: pod::Object) -> Vec<u8> {
    let out =
        pod::serialize::PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object));
    // Writing to memory does not fail; an empty parameter is skipped.
    out.map(|(c, _)| c.into_inner()).unwrap_or_default()
}

fn format_param() -> pod::Object {
    let rate = |num| Fraction { num, denom: 1 };
    object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle {
                width: 1920,
                height: 1080
            },
            Rectangle {
                width: 1,
                height: 1
            },
            Rectangle {
                width: 16384,
                height: 16384
            }
        ),
        // Pictures come whenever something changes, …
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            rate(0),
            rate(0),
            rate(1000)
        ),
        // … as fast as the screen can show them.
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            rate(240),
            rate(1),
            rate(1000)
        ),
    )
}

fn raw(key: u32, value: Value) -> pod::Property {
    pod::Property {
        key,
        flags: PropertyFlags::empty(),
        value,
    }
}

/// Ordinary memory, and enough buffers to keep one.
fn buffers_param() -> pod::Object {
    use pw::spa::utils::{Choice, ChoiceEnum, ChoiceFlags};
    let memory = (1 << spa::SPA_DATA_MemPtr) | (1 << spa::SPA_DATA_MemFd);
    let int = |c| Value::Choice(pod::ChoiceValue::Int(Choice(ChoiceFlags::empty(), c)));
    pod::Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            raw(
                spa::SPA_PARAM_BUFFERS_buffers,
                int(ChoiceEnum::Range {
                    default: 5,
                    min: 3,
                    max: 16,
                }),
            ),
            raw(
                spa::SPA_PARAM_BUFFERS_dataType,
                int(ChoiceEnum::Flags {
                    default: memory,
                    flags: vec![memory],
                }),
            ),
        ],
    }
}

fn crop_param() -> pod::Object {
    pod::Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: ParamType::Meta.as_raw(),
        properties: vec![
            raw(
                spa::SPA_PARAM_META_type,
                Value::Id(pw::spa::utils::Id(spa::SPA_META_VideoCrop)),
            ),
            raw(
                spa::SPA_PARAM_META_size,
                Value::Int(size_of::<spa::spa_meta_region>() as i32),
            ),
        ],
    }
}
