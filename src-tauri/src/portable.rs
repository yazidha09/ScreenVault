//! The portable copy: unpacked from a zip and run from any folder, a USB drive too. A file named
//! `portable.txt` next to the program makes ScreenVault keep everything in the `Data` folder beside it:
//! the library, its settings, the picture model and what the windows store. Starting with Windows and the
//! Print Screen key stay off until the user asks for them, and a new version is downloaded by hand, since
//! there is no installer to run.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MARKER: &str = "portable.txt";

/// The `Data` folder, if this is the portable copy.
pub fn data() -> Option<&'static Path> {
    static DATA: OnceLock<Option<PathBuf>> = OnceLock::new();
    DATA.get_or_init(|| {
        let program = std::env::current_exe().ok()?;
        let folder = program.parent()?;
        folder.join(MARKER).is_file().then(|| folder.join("Data"))
    })
    .as_deref()
}

pub fn on() -> bool {
    data().is_some()
}

/// What only the program uses, kept apart from the user's things: the picture model and the profile of the
/// windows (otherwise in AppData).
pub fn program_data() -> Option<PathBuf> {
    data().map(|d| d.join("App"))
}
