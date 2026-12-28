//! Serves images to the interface as `sv://thumb/<id>`, `sv://full/<id>`, `sv://page/<id>/<page>` (of PDFs,
//! from 1), `sv://draft/<number>`, and, while the vault is open, `sv://vault/<id>` and `sv://vault-thumb/<id>`.
//! Only library ids are accepted, never paths, so the interface cannot be tricked into reading other
//! files.

use crate::{editor, Vault};
use screenvault_core::{document, imaging, library, Error, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use tauri::http::{header, Request, Response, StatusCode};
use tauri::{AppHandle, Manager};

/// Videos are handed out in pieces of this size, so that long ones do not fill the memory.
const PIECE: u64 = 4 << 20;

pub fn respond(app: &AppHandle, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let mut parts = request.uri().path().trim_matches('/').split('/');
    let (kind, raw) = (parts.next(), parts.next());
    let target = (kind, raw.and_then(|id| id.parse::<i64>().ok()));
    let page = parts.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(1);
    let Some(vault) = app.try_state::<Vault>() else { return status(StatusCode::NOT_FOUND) };
    if let (Some(kind @ ("vault" | "vault-thumb")), Some(id)) = (kind, raw) {
        return locked(app, &vault, id, kind == "vault-thumb");
    }
    let result = match target {
        (Some("thumb"), Some(id)) => thumb(&vault, id),
        (Some("page"), Some(id)) => page_of(&vault, id, page),
        (Some("full"), Some(id)) => match full(&vault, id, request.headers().get(header::RANGE)) {
            Ok(Full::Whole(bytes, mime)) => Ok((bytes, mime)),
            Ok(Full::Piece(response)) => return response,
            Err(e) => Err(e),
        },
        (Some("draft"), Some(n)) => {
            editor::bitmap(&vault, n).map(|b| (b, "image/bmp")).ok_or(Error::Invalid("no such draft".into()))
        }
        _ => return status(StatusCode::NOT_FOUND),
    };
    match result {
        Ok((bytes, mime)) => finish(Response::builder().header(header::CONTENT_TYPE, mime), bytes),
        Err(_) => status(StatusCode::NOT_FOUND),
    }
}

fn finish(builder: tauri::http::response::Builder, bytes: Vec<u8>) -> Response<Vec<u8>> {
    builder
        // Ids are never reused and originals are never edited, so this can be kept.
        .header(header::CACHE_CONTROL, "private, max-age=86400")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        // Lets the editor read pixels back. Only our own windows can reach this address at all.
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(bytes)
        .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR))
}

/// A picture from the vault, decrypted in memory. Never kept by the web view, not even in its cache.
fn locked(app: &AppHandle, vault: &Vault, id: &str, thumb: bool) -> Response<Vec<u8>> {
    let read = crate::locked::folder(app).and_then(|dir| vault.locked.with(|key| screenvault_core::vault::read(key, &dir, id, thumb)));
    let Ok(bytes) = read else { return status(StatusCode::NOT_FOUND) };
    let mime = imaging::sniff(&bytes[..bytes.len().min(64)]).map_or("application/octet-stream", imaging::mime);
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(bytes)
        .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR))
}

fn status(code: StatusCode) -> Response<Vec<u8>> {
    let mut r = Response::new(Vec::new());
    *r.status_mut() = code;
    r
}

/// A page of a PDF, drawn as a picture.
fn page_of(vault: &Vault, id: i64, page: u32) -> Result<(Vec<u8>, &'static str)> {
    let (path, format) = library::locate(&vault.db, id)?;
    if format != "pdf" {
        return Err(Error::Invalid("not a PDF".into()));
    }
    let picture = document::Document::open(&path)?.render(page.saturating_sub(1), document::READ_WIDTH)?;
    let mut png = Vec::new();
    picture.write_to(&mut std::io::Cursor::new(&mut png), imaging::PNG)?;
    Ok((png, "image/png"))
}

fn thumb(vault: &Vault, id: i64) -> Result<(Vec<u8>, &'static str)> {
    let path = library::thumbnail(&vault.db, &vault.pipeline.settings().cache_dir, id)?;
    Ok((std::fs::read(path)?, "image/jpeg"))
}

enum Full {
    Whole(Vec<u8>, &'static str),
    Piece(Response<Vec<u8>>),
}

fn full(vault: &Vault, id: i64, range: Option<&header::HeaderValue>) -> Result<Full> {
    let (path, format) = library::locate(&vault.db, id)?;
    if format == "tiff" || format == "pdf" {
        // The web view cannot show TIFF. Of a PDF, the first page.
        let mut png = Vec::new();
        imaging::decode(&path)?.write_to(&mut std::io::Cursor::new(&mut png), imaging::PNG)?;
        return Ok(Full::Whole(png, "image/png"));
    }
    if format != "mp4" {
        return Ok(Full::Whole(std::fs::read(path)?, imaging::mime(&format)));
    }
    // Players ask for the parts they need, which is also how jumping to a time works.
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let Some((from, to)) = piece(range.and_then(|r| r.to_str().ok()), size) else {
        return Ok(Full::Piece(status(StatusCode::RANGE_NOT_SATISFIABLE)));
    };
    let mut bytes = vec![0; (to - from + 1) as usize];
    file.seek(SeekFrom::Start(from))?;
    file.read_exact(&mut bytes)?;
    let builder = Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, imaging::mime(&format))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{size}"));
    Ok(Full::Piece(finish(builder, bytes)))
}

/// First and last byte to send for a `Range` header, at most one piece.
fn piece(range: Option<&str>, size: u64) -> Option<(u64, u64)> {
    let last = size.checked_sub(1)?;
    let (from, to) = match range.and_then(|r| r.strip_prefix("bytes=")).and_then(|r| r.split_once('-')) {
        None => (0, last),
        Some(("", tail)) => (size.saturating_sub(tail.parse().ok()?), last),
        Some((from, "")) => (from.parse().ok()?, last),
        Some((from, to)) => (from.parse().ok()?, to.parse::<u64>().ok()?.min(last)),
    };
    (from <= to).then(|| (from, to.min(from + PIECE - 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_get_the_parts_they_ask_for() {
        assert_eq!(piece(None, 100), Some((0, 99)));
        assert_eq!(piece(Some("bytes=0-"), 100), Some((0, 99)));
        assert_eq!(piece(Some("bytes=10-19"), 100), Some((10, 19)));
        assert_eq!(piece(Some("bytes=-5"), 100), Some((95, 99)));
        assert_eq!(piece(Some("bytes=50-5000"), 100), Some((50, 99)));
        assert_eq!(piece(Some("bytes=0-"), PIECE * 3), Some((0, PIECE - 1)));
        for bad in ["bytes=100-", "bytes=9-3", "bytes=x-"] {
            assert_eq!(piece(Some(bad), 100), None, "{bad}");
        }
        assert_eq!(piece(None, 0), None);
    }
}
