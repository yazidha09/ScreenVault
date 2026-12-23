//! Adding a language to the text recognition built into Windows, to read text written in it.
//!
//! Windows keeps each language as an optional part that comes from Windows Update. Adding one needs
//! administrator rights, so Windows asks the user first; ScreenVault itself sends nothing anywhere.

use screenvault_core::{ocr, Error, Result};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// What Windows can learn to read, by the tag of its part on Windows Update.
pub const ADDABLE: &[(&str, &str)] = &[
    ("ar-SA", "Arabic"),
    ("bg-BG", "Bulgarian"),
    ("zh-CN", "Chinese (simplified)"),
    ("zh-TW", "Chinese (traditional)"),
    ("hr-HR", "Croatian"),
    ("cs-CZ", "Czech"),
    ("da-DK", "Danish"),
    ("nl-NL", "Dutch"),
    ("en-US", "English"),
    ("fi-FI", "Finnish"),
    ("fr-FR", "French"),
    ("de-DE", "German"),
    ("el-GR", "Greek"),
    ("hu-HU", "Hungarian"),
    ("it-IT", "Italian"),
    ("ja-JP", "Japanese"),
    ("ko-KR", "Korean"),
    ("nb-NO", "Norwegian"),
    ("pl-PL", "Polish"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("pt-PT", "Portuguese (Portugal)"),
    ("ro-RO", "Romanian"),
    ("ru-RU", "Russian"),
    ("sr-Cyrl-RS", "Serbian (Cyrillic)"),
    ("sr-Latn-RS", "Serbian (Latin)"),
    ("sk-SK", "Slovak"),
    ("sl-SI", "Slovenian"),
    ("es-ES", "Spanish"),
    ("sv-SE", "Swedish"),
    ("tr-TR", "Turkish"),
];

/// The languages above that Windows cannot read yet.
pub fn addable() -> Vec<ocr::Language> {
    let base = |t: &str| t.split('-').next().unwrap_or("").to_ascii_lowercase();
    let have: Vec<String> = ocr::languages().iter().map(|l| l.tag.to_ascii_lowercase()).collect();
    ADDABLE
        .iter()
        // Chinese and Portuguese come in two kinds; the others are one language whatever the region.
        .filter(|(tag, _)| {
            let t = tag.to_ascii_lowercase();
            !have.iter().any(|h| *h == t || !matches!(base(&t).as_str(), "zh" | "pt" | "sr") && base(h) == base(&t))
        })
        .map(|(tag, name)| ocr::Language { tag: (*tag).into(), name: (*name).into() })
        .collect()
}

/// Adds a language from the list above, after Windows has asked the user. Takes from seconds to a
/// few minutes, as Windows downloads it.
pub fn add(tag: &str) -> Result<()> {
    let Some((tag, name)) = ADDABLE.iter().find(|(t, _)| t.eq_ignore_ascii_case(tag)) else {
        return Err(Error::Invalid("Windows cannot read that language.".into()));
    };
    // The tag comes from the list above, never from outside, so it is safe inside the command.
    let command = format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -Command \"try {{ Add-WindowsCapability -Online -Name 'Language.OCR~~~{tag}~0.0.1.0' -ErrorAction Stop | Out-Null }} catch {{ exit 1 }}\""
    );
    let parameters = HSTRING::from(command);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: w!("powershell.exe"),
        lpParameters: windows::core::PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the structure is filled in as Windows requires, and the strings outlive the call. The
    // process handle is ours to close.
    unsafe {
        if ShellExecuteExW(&mut info).is_err() {
            return Err(Error::Invalid(if GetLastError() == ERROR_CANCELLED {
                "Windows did not get permission, so nothing was added.".into()
            } else {
                format!("Windows could not start adding {name}.")
            }));
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code != 0 {
            return Err(Error::Invalid(format!(
                "Windows could not add {name}. It needs the internet once, for Windows Update."
            )));
        }
    }
    ocr::languages_changed();
    Ok(())
}
