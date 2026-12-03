//! Clips for the player on Linux. The web view there (WebKitGTK) hands video files to GStreamer, which
//! cannot read Tauri's `asset:` addresses, but plays from HTTP. This is the smallest server that will
//! do: only on this computer, only clips that were opened in the player, and only for whoever knows
//! the random key in the address.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Requests answered at the same time; a player needs two or three.
const MAX_REQUESTS: usize = 16;
const MAX_HEADER: usize = 8 * 1024;

struct Server {
    port: u16,
    key: String,
    clips: Mutex<HashMap<i64, PathBuf>>,
    requests: AtomicUsize,
}

/// The address the player can load this clip from.
pub fn url(id: i64, path: &Path) -> Result<String, String> {
    static SERVER: OnceLock<Result<Arc<Server>, String>> = OnceLock::new();
    let s = SERVER
        .get_or_init(|| start().map_err(|e| format!("The player could not be started: {e}")))
        .as_ref()
        .map_err(Clone::clone)?;
    s.clips
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(id, path.to_owned());
    Ok(format!("http://127.0.0.1:{}/{}/{id}", s.port, s.key))
}

fn start() -> io::Result<Arc<Server>> {
    let mut random = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let server = Arc::new(Server {
        port: listener.local_addr()?.port(),
        key: random.iter().map(|b| format!("{b:02x}")).collect(),
        clips: Mutex::default(),
        requests: AtomicUsize::new(0),
    });
    let s = server.clone();
    std::thread::Builder::new()
        .name("player-server".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => s.accept(stream),
                    // E.g. too many open files.
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
    Ok(server)
}

impl Server {
    fn accept(self: &Arc<Self>, stream: TcpStream) {
        if self.requests.fetch_add(1, Ordering::SeqCst) >= MAX_REQUESTS {
            self.requests.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let s = self.clone();
        let spawned = std::thread::Builder::new()
            .name("player-request".into())
            .spawn(move || {
                // The player closes the connection whenever it seeks: not worth a message.
                if let Err(e) = s.answer(&stream) {
                    tracing::trace!(error = %e, "player request ended");
                }
                let _ = stream.shutdown(Shutdown::Both);
                s.requests.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.requests.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn answer(&self, mut stream: &TcpStream) -> io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut header = Vec::new();
        let mut buf = [0u8; 1024];
        while !header.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buf)?;
            if n == 0 || header.len() + n > MAX_HEADER {
                return Ok(());
            }
            header.extend_from_slice(&buf[..n]);
        }
        let header = String::from_utf8_lossy(&header);
        let mut lines = header.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (method, address) = (
            first.next().unwrap_or_default(),
            first.next().unwrap_or_default(),
        );
        let file = self.clip(address).and_then(|p| File::open(p).ok());
        let (Some(mut file), true) = (file, matches!(method, "GET" | "HEAD")) else {
            return stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        };
        let size = file.metadata()?.len();
        let wanted = lines
            .filter_map(|l| l.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("range"))
            .map(|(_, v)| range(v.trim(), size));
        let (status, start, len) = match wanted {
            None => ("200 OK".to_owned(), 0, size),
            Some(Some((a, b))) => (
                format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{size}"),
                a,
                b - a + 1,
            ),
            Some(None) => (
                format!("416 Range Not Satisfiable\r\nContent-Range: bytes */{size}"),
                0,
                0,
            ),
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nContent-Length: {len}\r\n\
             Accept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
        )?;
        if method == "GET" {
            file.seek(SeekFrom::Start(start))?;
            io::copy(&mut file.take(len), &mut stream)?;
        }
        Ok(())
    }

    /// `/<key>/<clip>`, possibly followed by `?…`.
    fn clip(&self, address: &str) -> Option<PathBuf> {
        let (key, id) = address
            .split('?')
            .next()?
            .strip_prefix('/')?
            .split_once('/')?;
        let id: i64 = id.parse().ok()?;
        let clips = self.clips.lock().unwrap_or_else(|p| p.into_inner());
        (key == self.key).then(|| clips.get(&id).cloned())?
    }
}

/// First and last byte of `bytes=a-b`, `bytes=a-` or `bytes=-n`; `None` if there is nothing there.
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    let last = size.checked_sub(1)?;
    let (a, b) = match (a.trim(), b.trim()) {
        ("", n) => (
            size.saturating_sub(n.parse().ok().filter(|n| *n > 0)?),
            last,
        ),
        (a, "") => (a.parse().ok()?, last),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(last)),
    };
    (a <= b).then_some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(url: &str, method: &str, range: &str) -> (String, Vec<u8>) {
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let mut s = TcpStream::connect(host).unwrap();
        write!(
            s,
            "{method} /{path} HTTP/1.1\r\nHost: {host}\r\n{range}\r\n"
        )
        .unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let body = out.split_off(end);
        (String::from_utf8(out).unwrap(), body)
    }

    #[test]
    fn serves_opened_clips_in_parts_and_nothing_else() {
        let file = std::env::temp_dir().join(format!("luhave-player-{}.mp4", std::process::id()));
        let data: Vec<u8> = (0..100_000u32).map(|n| n as u8).collect();
        std::fs::write(&file, &data).unwrap();
        let url = url(7, &file).unwrap();

        let (h, body) = get(&format!("{url}?clip=7"), "GET", "");
        assert!(h.starts_with("HTTP/1.1 200"), "{h}");
        assert!(body == data);
        let (h, body) = get(&url, "GET", "Range: bytes=500-1499\r\n");
        assert!(
            h.contains("206") && h.contains("bytes 500-1499/100000"),
            "{h}"
        );
        assert!(body == data[500..1500]);
        let (_, body) = get(&url, "GET", "range: bytes=99990-\r\n");
        assert!(body == data[99_990..]);
        let (h, body) = get(&url, "HEAD", "");
        assert!(h.contains("Content-Length: 100000") && body.is_empty());
        let (h, _) = get(&url, "GET", "Range: bytes=100000-\r\n");
        assert!(h.contains("416"), "{h}");

        let wrong_key = format!(
            "{}/{}/7",
            &url[..url[8..].find('/').unwrap() + 8],
            "0".repeat(32)
        );
        for (u, m) in [
            (wrong_key, "GET"),
            (url.replace("/7", "/8"), "GET"),
            (url, "POST"),
        ] {
            let (h, body) = get(&u, m, "");
            assert!(h.contains("404") && body.is_empty(), "{m} {u}: {h}");
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(range("bytes=2-50", 10), Some((2, 9)));
        assert_eq!(range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(range("bytes=-30", 10), Some((0, 9)));
        for bad in ["bytes=10-", "bytes=5-4", "bytes=-0", "bytes=a-", "x"] {
            assert_eq!(range(bad, 10), None, "{bad}");
        }
        assert_eq!(range("bytes=0-", 0), None);
    }
}
