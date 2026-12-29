//! Screenshots from a phone, over the home network. ScreenVault shows a QR code; the phone's browser opens the
//! page behind it and sends pictures straight here. No app on the phone, no account, nothing on the internet.
//!
//! The page exists only while its window is open (and at most 15 minutes without use), only on the local
//! network, and only for whoever has the code: its address holds a random secret. Only pictures are taken,
//! each into the library like an import.
//!
//! The other way works the same: screenshots chosen in ScreenVault, and only those, can be saved on the phone.

use crate::Vault;
use screenvault_core::i18n::tr;
use screenvault_core::pipeline::Origin;
use screenvault_core::{imaging, storage, Error, Result};
use serde::Serialize;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const MAX_HEAD: usize = 16 << 10;
const MAX_PICTURE: usize = 60 << 20;
/// Without anything sent for this long, the page goes away.
const IDLE: Duration = Duration::from_secs(15 * 60);
/// Phones send one picture after another; more at once is somebody else.
const AT_ONCE: usize = 4;

/// What the window shows: the address, and the QR code for it as rows of '1' (dark) and '0'.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    address: String,
    size: usize,
    code: String,
}

struct Running {
    session: Session,
    stop: Arc<AtomicBool>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// A screenshot the phone may save.
struct Shared {
    name: String,
    path: PathBuf,
}

/// What the phone may save: what was chosen in ScreenVault, nothing else.
static SHARED: Mutex<Vec<Shared>> = Mutex::new(Vec::new());

/// Opens the page to send screenshots from the phone, or says where it is if it is open already.
pub fn start(app: &AppHandle) -> Result<Session> {
    SHARED.lock().unwrap().clear();
    open(app)
}

/// Opens the page with `ids` ready to be saved on the phone. Screenshots in the vault are not offered.
pub fn share(app: &AppHandle, ids: &[i64]) -> Result<Session> {
    let vault = app.state::<Vault>();
    let mut shared = Vec::new();
    for &id in ids {
        // Only what is in the library: the vault keeps its screenshots elsewhere.
        if let Ok((path, _)) = screenvault_core::library::locate(&vault.db, id) {
            if path.is_file() {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                shared.push(Shared { name, path });
            }
        }
    }
    if shared.is_empty() {
        return Err(Error::Invalid("These screenshots are no longer on this computer.".into()));
    }
    *SHARED.lock().unwrap() = shared;
    open(app)
}

fn open(app: &AppHandle) -> Result<Session> {
    let mut running = RUNNING.lock().unwrap();
    if let Some(r) = running.as_ref() {
        return Ok(r.session.clone());
    }
    // For testing: this computer only, which Windows' firewall does not ask about.
    let only_here = std::env::var_os("SCREENVAULT_PHONE_LOCAL").is_some();
    let ip = if only_here { Some(IpAddr::from([127, 0, 0, 1])) } else { local_address() };
    let ip = ip
        .ok_or_else(|| Error::Invalid("This computer is not connected to a network. Connect it to your Wi-Fi first.".into()))?;
    // Only on the address the phone can reach: not on every network this computer is part of.
    let listener = TcpListener::bind((ip, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let secret: String = screenvault_core::crypto::random_bytes(16)?.iter().map(|b| format!("{b:02x}")).collect();
    let address = format!("http://{ip}:{port}/{secret}");
    let (size, code) = qr_of(&address)?;
    let session = Session { address, size, code };
    let stop = Arc::new(AtomicBool::new(false));
    serve(app.clone(), listener, format!("/{secret}"), stop.clone())?;
    *running = Some(Running { session: session.clone(), stop });
    Ok(session)
}

/// The QR code of `text`: its width, and its squares row by row, "1" for dark.
fn qr_of(text: &str) -> Result<(usize, String)> {
    let qr = qrcode::QrCode::new(text.as_bytes()).map_err(|e| Error::Invalid(e.to_string()))?;
    Ok((qr.width(), qr.to_colors().iter().map(|c| if *c == qrcode::Color::Dark { '1' } else { '0' }).collect()))
}

/// Closes the page.
pub fn stop() {
    if let Some(r) = RUNNING.lock().unwrap().take() {
        r.stop.store(true, Relaxed);
    }
    SHARED.lock().unwrap().clear();
}

/// The address of this computer on the network that leads outside, usually the Wi-Fi. Nothing is sent:
/// connecting a UDP socket only chooses the way.
fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("8.8.8.8", 80)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

fn serve(app: AppHandle, listener: TcpListener, root: String, stop: Arc<AtomicBool>) -> Result<()> {
    let busy = Arc::new(AtomicUsize::new(0));
    let used = Arc::new(Mutex::new(Instant::now()));
    std::thread::Builder::new().name("sv-phone".into()).spawn(move || {
        while !stop.load(Relaxed) {
            match listener.accept() {
                Ok((stream, _)) if busy.load(Relaxed) < AT_ONCE => {
                    busy.fetch_add(1, Relaxed);
                    let (app, root, busy, used) = (app.clone(), root.clone(), busy.clone(), used.clone());
                    std::thread::spawn(move || {
                        if let Err(e) = answer(&app, stream, &root, &used) {
                            eprintln!("phone: {e}");
                        }
                        busy.fetch_sub(1, Relaxed);
                    });
                }
                Ok(_) => {} // dropped: too many at once
                Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
            if used.lock().unwrap().elapsed() > IDLE {
                stop.store(true, Relaxed);
                let mut running = RUNNING.lock().unwrap();
                if running.as_ref().is_some_and(|r| Arc::ptr_eq(&r.stop, &stop)) {
                    *running = None;
                }
                let _ = app.emit("phone-stopped", ());
            }
        }
    })?;
    Ok(())
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    /// What came with the head of the body.
    rest: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }
}

fn read_head(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let end = loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if buf.len() > MAX_HEAD {
            return Ok(None);
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (first.next().unwrap_or_default().to_owned(), first.next().unwrap_or_default().to_owned());
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect();
    Ok(Some(Request { method, path, headers, rest: buf[end + 4..].to_vec() }))
}

fn reply(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn answer(app: &AppHandle, mut stream: TcpStream, root: &str, used: &Mutex<Instant>) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let Some(request) = read_head(&mut stream)? else { return Ok(()) };
    let path = request.path.split('?').next().unwrap_or_default();
    let json = |e: &str| serde_json::json!({ "error": tr(e) }).to_string();
    match (request.method.as_str(), path) {
        ("GET", p) if p == root || p == format!("{root}/") => {
            *used.lock().unwrap() = Instant::now();
            // The window ticks off "your phone is connected".
            let _ = app.emit("phone-opened", ());
            reply(&mut stream, "200 OK", "text/html; charset=utf-8", page().as_bytes())
        }
        ("POST", p) if p == format!("{root}/send") => {
            *used.lock().unwrap() = Instant::now();
            let length: usize = request.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(usize::MAX);
            if length > MAX_PICTURE {
                return reply(&mut stream, "413 Payload Too Large", "application/json", json("The picture is too large.").as_bytes());
            }
            let mut body = request.rest.clone();
            body.reserve(length.saturating_sub(body.len()));
            (&mut stream).take((length - body.len().min(length)) as u64).read_to_end(&mut body)?;
            body.truncate(length);
            let name = request.header("x-name").map(decode).unwrap_or_default();
            match receive(app, &name, &body) {
                Ok(saved) => reply(&mut stream, "200 OK", "application/json", serde_json::json!({ "name": saved }).to_string().as_bytes()),
                Err(e) => reply(&mut stream, "400 Bad Request", "application/json", json(&e.to_string()).as_bytes()),
            }
        }
        ("GET", p) if p == format!("{root}/list") => {
            *used.lock().unwrap() = Instant::now();
            let list: Vec<_> = SHARED
                .lock()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(n, s)| serde_json::json!({ "n": n, "name": s.name, "video": kind_of(&s.path).starts_with("video/") }))
                .collect();
            reply(&mut stream, "200 OK", "application/json", serde_json::Value::from(list).to_string().as_bytes())
        }
        ("GET", p) if p.starts_with(&format!("{root}/file/")) => {
            *used.lock().unwrap() = Instant::now();
            let n: Option<usize> = p[root.len() + 6..].parse().ok();
            let found = n.and_then(|n| SHARED.lock().unwrap().get(n).map(|s| (s.name.clone(), s.path.clone())));
            let Some((name, path)) = found else { return reply(&mut stream, "404 Not Found", "text/plain", b"Not found") };
            let saving = request.path.ends_with("?save");
            send_file(&mut stream, &path, &name, saving)?;
            if saving {
                let _ = app.emit("phone-saved", &name);
            }
            Ok(())
        }
        _ => reply(&mut stream, "404 Not Found", "text/plain", b"Not found"),
    }
}

/// What a file is, for the phone's browser, from its first bytes.
fn kind_of(path: &Path) -> &'static str {
    let mut head = [0u8; 64];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    match imaging::sniff(&head[..n]) {
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("tiff") => "image/tiff",
        Some("mp4") => "video/mp4",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Sends a file as it is, without reading it all into memory. `saving` asks the phone to keep it.
fn send_file(stream: &mut TcpStream, path: &Path, name: &str, saving: bool) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    // The name as it is for the browsers that understand it, and plain for the others.
    let plain: String = name.chars().map(|c| if c.is_ascii_graphic() && !"\"%;".contains(c) || c == ' ' { c } else { '_' }).collect();
    let encoded: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let disposition = if saving { "attachment" } else { "inline" };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {length}\r\nContent-Disposition: {disposition}; filename=\"{plain}\"; filename*=UTF-8''{encoded}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        kind_of(path)
    );
    stream.write_all(head.as_bytes())?;
    std::io::copy(&mut file, stream)?;
    stream.flush()
}

/// Keeps a picture the phone sent, as an import into the library.
fn receive(app: &AppHandle, name: &str, body: &[u8]) -> Result<String> {
    let format = imaging::sniff(&body[..body.len().min(64)])
        .filter(|f| !matches!(*f, "mp4" | "pdf"))
        .ok_or_else(|| Error::Invalid("This is not a picture ScreenVault can keep.".into()))?;
    let vault = app.state::<Vault>();
    let dir = storage::month_dir(&vault.pipeline.settings().storage_dir, screenvault_core::now_ms());
    let (path, mut file) = storage::claim_name(&dir, &file_name(name, format))?;
    let written = file.write_all(body).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    vault.pipeline.import(vec![path.clone()], Origin::User)?;
    let saved = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let _ = app.emit("phone-received", &saved);
    Ok(saved)
}

/// The phone's name for the picture, without anything that could reach outside the folder, and with an
/// extension that says what it is.
fn file_name(name: &str, format: &str) -> String {
    let base = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut clean: String = base.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).take(120).collect();
    clean = clean.trim().trim_start_matches('.').to_owned();
    if clean.is_empty() {
        clean = "Phone screenshot".into(); // claim_name numbers it if there is one already
    }
    let ext = format;
    let has = Path::new(&clean).extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case(ext) || (ext == "jpg" && e.eq_ignore_ascii_case("jpeg")) || (ext == "tiff" && e.eq_ignore_ascii_case("tif"))
    });
    if has { clean } else { format!("{clean}.{ext}") }
}

/// `%20` and the like, as `encodeURIComponent` writes them.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The page the phone shows, in the language of ScreenVault's interface.
fn page() -> String {
    let say = |s: &str| tr(s).into_owned();
    let html = |s: &str| say(s).replace('&', "&amp;").replace('<', "&lt;");
    let words = serde_json::json!({
        "sent": say("Sent"),
        "done": say("Done. You can send more, or close this page."),
        "failed": say("Could not be sent"),
        "gone": say("ScreenVault has closed this page. Scan the code again."),
        "save": say("Save"),
        "saved": say("Saved"),
    });
    format!(
        r#"<!doctype html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>ScreenVault</title>
<style>
  :root {{ color-scheme: dark; font-family: system-ui, -apple-system, "Segoe UI", sans-serif; }}
  body {{ margin: 0; background: #0c0d10; color: #e8e9ec; }}
  main {{ max-width: 520px; margin: 0 auto; padding: 36px 22px; }}
  h1 {{ font-size: 24px; margin: 0 0 8px; }}
  p {{ color: #9a9fab; line-height: 1.5; margin: 0 0 22px; }}
  label {{ display: block; text-align: center; padding: 18px; border-radius: 16px; background: #7c8cff; color: #0c0d10; font-size: 18px; font-weight: 650; }}
  ul {{ list-style: none; padding: 0; margin: 22px 0 0; }}
  li {{ padding: 10px 2px; border-bottom: 1px solid #23262d; overflow-wrap: anywhere; }}
  li.ok {{ color: #4cd18a; }} li.bad {{ color: #ff6b6b; }}
  #done {{ margin-top: 18px; }}
  #shared[hidden] {{ display: none; }}
  #shared {{ margin-bottom: 34px; }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(140px, 1fr)); gap: 12px; }}
  figure {{ margin: 0; background: #16181c; border: 1px solid #23262d; border-radius: 14px; overflow: hidden; }}
  figure img, figure video {{ display: block; width: 100%; height: 150px; object-fit: cover; background: #000; }}
  figcaption {{ padding: 8px 10px 10px; font-size: 13px; color: #9a9fab; overflow-wrap: anywhere; }}
  figure a {{ display: block; margin-top: 8px; text-align: center; padding: 9px; border-radius: 10px; background: #7c8cff; color: #0c0d10; font-weight: 650; text-decoration: none; }}
  figure a.done {{ background: #23262d; color: #4cd18a; }}
</style>
</head>
<body>
<main>
  <section id="shared" hidden>
    <h1>{from_title}</h1>
    <p>{from_intro}</p>
    <div class="grid" id="grid"></div>
  </section>
  <h1>{title}</h1>
  <p>{intro}</p>
  <label>{choose}<input id="files" type="file" accept="image/*" multiple hidden></label>
  <ul id="list"></ul>
  <p id="done"></p>
</main>
<script>
const words = {words};
const base = location.pathname.replace(/\/$/, "");
let shown = "";
// What ScreenVault offers, kept up to date while the page is open.
async function refresh() {{
  try {{
    const r = await fetch(base + "/list");
    if (!r.ok) return;
    const items = await r.json();
    const now = JSON.stringify(items);
    if (now === shown) return;
    shown = now;
    const grid = document.getElementById("grid");
    grid.replaceChildren();
    for (const item of items) {{
      const figure = document.createElement("figure");
      const media = document.createElement(item.video ? "video" : "img");
      media.src = base + "/file/" + item.n;
      if (item.video) {{ media.controls = true; media.preload = "metadata"; }} else {{ media.alt = item.name; media.loading = "lazy"; }}
      const caption = document.createElement("figcaption");
      caption.textContent = item.name;
      const save = document.createElement("a");
      save.href = base + "/file/" + item.n + "?save";
      save.download = item.name;
      save.textContent = words.save;
      save.addEventListener("click", () => {{ save.textContent = "✓ " + words.saved; save.className = "done"; }});
      caption.append(save);
      figure.append(media, caption);
      grid.append(figure);
    }}
    document.getElementById("shared").hidden = items.length === 0;
  }} catch {{}}
}}
refresh();
setInterval(refresh, 4000);
const list = document.getElementById("list"), done = document.getElementById("done");
document.getElementById("files").addEventListener("change", async (e) => {{
  done.textContent = "";
  for (const file of [...e.target.files]) {{
    const li = document.createElement("li");
    li.textContent = file.name + " …";
    list.prepend(li);
    try {{
      const r = await fetch(base + "/send", {{ method: "POST", headers: {{ "X-Name": encodeURIComponent(file.name) }}, body: file }});
      const answer = await r.json().catch(() => ({{}}));
      if (!r.ok) throw new Error(r.status === 404 ? words.gone : answer.error || r.status);
      li.textContent = "✓ " + words.sent + ": " + (answer.name || file.name);
      li.className = "ok";
    }} catch (err) {{
      li.textContent = "✗ " + words.failed + ": " + file.name + " (" + (err.message === "Failed to fetch" ? words.gone : err.message) + ")";
      li.className = "bad";
    }}
  }}
  done.textContent = words.done;
  e.target.value = "";
}});
</script>
</body>
</html>"#,
        lang = if screenvault_core::i18n::is_french() { "fr" } else { "en" },
        title = html("Send to ScreenVault"),
        from_title = html("From your computer"),
        from_intro = html("Tap Save under a screenshot to keep it on this phone. On an iPhone you can also touch and hold a picture, then tap Save to Photos."),
        intro = html("Pick screenshots on this phone. They go straight to your computer over your Wi-Fi, and nowhere else."),
        choose = html("Choose screenshots"),
        words = words,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_reads_back_as_the_address() {
        let address = "http://192.168.1.23:51234/2594ff0be90946a243b74643c34638a0";
        let (size, code) = qr_of(address).unwrap();
        // Drawn as the window draws it: a white border of 4, then square by square.
        let (scale, margin) = (6u32, 4u32);
        let side = (size as u32 + 2 * margin) * scale;
        let mut rgba = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let (cx, cy) = ((x / scale) as i64 - margin as i64, (y / scale) as i64 - margin as i64);
                let inside = (0..size as i64).contains(&cx) && (0..size as i64).contains(&cy);
                let dark = inside && code.as_bytes()[cy as usize * size + cx as usize] == b'1';
                rgba.extend(if dark { [0, 0, 0, 255] } else { [255, 255, 255, 255] });
            }
        }
        let img = screenvault_core::imaging::from_rgba(rgba, side, side).unwrap();
        assert_eq!(screenvault_core::facts::read_codes(&img), [address]);
    }

    #[test]
    fn names_from_the_phone_stay_in_their_folder() {
        assert_eq!(file_name("Screenshot_20261228-101500.png", "png"), "Screenshot_20261228-101500.png");
        assert_eq!(file_name("../../Windows/evil.png", "png"), "evil.png");
        assert_eq!(file_name("C:\\x\\..\\a?b*.jpeg", "jpg"), "ab.jpeg", "Windows' forbidden characters go");
        assert_eq!(file_name("IMG_1.HEIC", "jpg"), "IMG_1.HEIC.jpg", "what it really is");
        assert_eq!((file_name("", "png").as_str(), file_name("...", "png").as_str()), ("Phone screenshot.png", "Phone screenshot.png"));
        assert_eq!(decode("Capture%20d%E2%80%99%C3%A9cran.png"), "Capture d’écran.png");
        assert_eq!(decode("100%"), "100%");
    }
}
