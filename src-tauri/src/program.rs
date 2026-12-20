//! Finding out which program a window belongs to, and what people call it.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

/// The executable that owns a window.
pub fn path_of(window: HWND) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: the handle is checked before use and closed afterwards; `len` holds the buffer's size.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.ok()?;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

/// "Google Chrome", "Discord" or the name of a game, for a window with this title.
pub fn name_of(window: HWND, title: &str) -> String {
    let path = path_of(window);
    let description = path.as_deref().and_then(description);
    friendly_name(path.as_deref(), description.as_deref(), title)
}

/// Programs that run others: their own name says nothing, the window's title does.
const HOSTS: &[&str] = &["applicationframehost", "java", "javaw", "python", "pythonw", "wwahost", "mshta", "dosbox"];
/// Descriptions that engines and packagers leave in place of the program's name.
const GENERIC: &[&str] = &["unityplayer", "unity playback engine", "bootstrappackagedgame", "electron", "nw.js", "application"];

fn friendly_name(path: Option<&Path>, description: Option<&str>, title: &str) -> String {
    let stem = path.and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let lower = stem.to_lowercase();
    if lower == "explorer" {
        return "File Explorer".into();
    }
    let title = title.trim();
    if HOSTS.contains(&lower.as_str()) && !title.is_empty() {
        return title.into();
    }
    let description = description.map(str::trim).unwrap_or_default();
    let usable = !description.is_empty()
        && !GENERIC.contains(&description.to_lowercase().as_str())
        && !description.to_lowercase().ends_with(".exe");
    if usable {
        description.into()
    } else if !title.is_empty() {
        title.into()
    } else {
        stem
    }
}

/// The description in an executable's version information, which Task Manager shows as its name.
fn description(path: &Path) -> Option<String> {
    let file = HSTRING::from(path.as_os_str());
    // SAFETY: the buffer has the size Windows asked for and outlives every pointer into it. Lengths
    // come from Windows: bytes for the translation table, characters for the string.
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |what: &str| -> Option<(*const u16, usize)> {
            let (mut at, mut len): (*mut c_void, u32) = (std::ptr::null_mut(), 0);
            let found = VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(what), &mut at, &mut len).as_bool();
            (found && !at.is_null() && len > 0).then_some((at as *const u16, len as usize))
        };
        let (table, bytes) = query("\\VarFileInfo\\Translation")?;
        std::slice::from_raw_parts(table, bytes / 2).as_chunks::<2>().0.iter().find_map(|language| {
            let key = format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", language[0], language[1]);
            let (text, len) = query(&key)?;
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            let text = text.trim_end_matches('\0').trim();
            (!text.is_empty()).then(|| text.to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(exe: &str, description: &str, title: &str) -> String {
        friendly_name(Some(Path::new(exe)), Some(description).filter(|d| !d.is_empty()), title)
    }

    #[test]
    fn programs_get_the_name_people_use() {
        assert_eq!(name("C:/x/brave.exe", "Brave Browser", "Cats - YouTube - Brave"), "Brave Browser");
        assert_eq!(name("C:/Windows/explorer.exe", "Windows Explorer", "Downloads"), "File Explorer");
        assert_eq!(name("C:/x/ApplicationFrameHost.exe", "Application Frame Host", "Calculator"), "Calculator");
        assert_eq!(name("C:/x/javaw.exe", "Java(TM) Platform SE binary", "Minecraft 1.21"), "Minecraft 1.21");
        assert_eq!(name("C:/x/Game.exe", "BootstrapPackagedGame", "Sons Of The Forest"), "Sons Of The Forest");
        assert_eq!(name("C:/x/tool.exe", "", ""), "tool");
        assert_eq!(friendly_name(None, None, "Untitled"), "Untitled");
    }

    #[test]
    fn reads_the_description_of_a_real_program() {
        let cmd = Path::new(r"C:\Windows\System32\cmd.exe");
        assert!(!description(cmd).unwrap().is_empty());
        assert_eq!(description(Path::new(r"C:\does\not\exist.exe")), None);
    }
}
