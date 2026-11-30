//! Arke's identity on the taskbar: its AppUserModelID, and what a pinned window starts (#589).
//!
//! Without one, Windows groups and pins a window by the process it belongs to and pins that
//! process's command line. Windows opened later by the resident Arke belong to `arke.exe
//! --background`, so a pin made from one of them started Arke in the background: no window, and
//! nothing seemed to happen. Each window now names Arke's ID and the relaunch command, a plain
//! `arke.exe`; Windows only uses a window's relaunch command when the window has an ID of its own.
//! The process takes the same ID (its jump list is the one shown on that taskbar button), and so do
//! the shortcuts Arke and its installer make, so a pin from the Start menu groups with the windows.
//!
//! The installed copy (the installer's) is `Koimsurai.Arke`; any other copy (portable, winget's,
//! a build) gets an ID of its own from where its exe is, so two copies don't share a taskbar
//! button or a jump list, as before when Windows derived the ID from the exe path.
//!
//! A window's properties must be taken off before it is gone, or Windows keeps them: that is done
//! as it is destroyed ([`forget_window`]).

use std::path::Path;

use arke_core::wide;
use parking_lot::Mutex;
use windows::Win32::Foundation::{E_OUTOFMEMORY, HWND, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
    PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{IShellLinkW, SetCurrentProcessExplicitAppUserModelID};
use windows::core::PCWSTR;

use crate::types::WindowRef;

/// The installed copy's ID (the installer's shortcuts carry it too, `installer/arke.iss`).
pub const INSTALLED: &str = "Koimsurai.Arke";

/// What a relaunch shows: Arke's name.
const DISPLAY_NAME: &str = "Arke";

/// The window properties Arke sets, the ID first.
const KEYS: [PROPERTYKEY; 4] = [
    PKEY_AppUserModel_ID,
    PKEY_AppUserModel_RelaunchCommand,
    PKEY_AppUserModel_RelaunchDisplayNameResource,
    PKEY_AppUserModel_RelaunchIconResource,
];

/// Arke's windows with properties set ([`label_window`]), by HWND.
static LABELED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// The ID of the copy at `exe`: [`INSTALLED`] for the installer's copy (`installed`), else one of
/// its own from the exe's path, the same for every spelling of it.
pub fn for_exe(exe: &Path, installed: bool) -> String {
    if installed {
        return INSTALLED.to_owned();
    }
    let path = exe.to_string_lossy().to_lowercase();
    format!(
        "{INSTALLED}.{:016x}",
        arke_core::hash::fnv1a(path.as_bytes())
    )
}

/// What a pinned window starts: the exe alone, quoted.
pub fn relaunch_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// The icon a pinned window shows: the exe's own.
fn icon_resource(exe: &Path) -> String {
    format!("{},0", exe.display())
}

/// Gives this process the ID `id`, before it opens a window or writes its jump list. Logged
/// when Windows refuses: the windows then go by the exe again.
pub fn set_for_process(id: &str) {
    let id = wide(id);
    // SAFETY: id is NUL-terminated and outlives the call.
    if let Err(err) = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(id.as_ptr())) } {
        log::warn!("no AppUserModelID for the process: {err}");
    }
}

/// Gives the shortcut `link` (before it is saved) the ID `id`, so that pinned from the Start
/// menu it shares the taskbar button of the windows.
pub fn set_for_link(link: &IShellLinkW, id: &str) -> windows::core::Result<()> {
    use windows::core::Interface as _;
    let store: IPropertyStore = link.cast()?;
    let value = crate::windows::jumplist::string_variant(id)
        .ok_or_else(|| windows::core::Error::from(E_OUTOFMEMORY))?;
    let key = PKEY_AppUserModel_ID;
    // SAFETY: a COM call on the link's property store; key and value outlive it.
    unsafe { store.SetValue(&raw const key, &raw const value) }?;
    // SAFETY: a COM call on the link's property store.
    unsafe { store.Commit() }
}

/// The property store of `hwnd`, one of this process's windows.
fn store_of(hwnd: isize) -> Option<IPropertyStore> {
    // SAFETY: hwnd is one of this process's live windows (the caller's word).
    match unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd as *mut _)) } {
        Ok(store) => Some(store),
        Err(err) => {
            log::debug!("no property store for window {hwnd:#x}: {err}");
            None
        }
    }
}

/// Gives `window`, one of Arke's live windows, the ID `id` and the relaunch command of the exe at
/// `exe`: pinned, it starts a plain `arke.exe` with its icon. UI thread.
pub fn label_window(window: WindowRef, id: &str, exe: &Path) {
    let hwnd = window.raw();
    let Some(store) = store_of(hwnd) else {
        return;
    };
    let texts = [
        id.to_owned(),
        relaunch_command(exe),
        DISPLAY_NAME.to_owned(),
        icon_resource(exe),
    ];
    for (key, text) in KEYS.iter().zip(texts) {
        let Some(value) = crate::windows::jumplist::string_variant(&text) else {
            continue;
        };
        // SAFETY: a COM call on the window's store; key and value outlive it. The store keeps a
        // copy of the value, which is freed when it drops.
        if let Err(err) = unsafe { store.SetValue(key, &raw const value) } {
            log::debug!("window {hwnd:#x} keeps no taskbar property: {err}");
        }
    }
    let mut labeled = LABELED.lock();
    if !labeled.contains(&hwnd) {
        labeled.push(hwnd);
    }
}

/// Takes the properties [`label_window`] set off the window `hwnd` as it is destroyed (GPUI's
/// `WM_DESTROY` handler): Windows keeps them otherwise. Any other window is left alone.
pub fn forget_window(hwnd: isize) {
    {
        let mut labeled = LABELED.lock();
        let Some(at) = labeled.iter().position(|&h| h == hwnd) else {
            return;
        };
        labeled.swap_remove(at);
    }
    let Some(store) = store_of(hwnd) else {
        return;
    };
    let empty = PROPVARIANT::default();
    for key in &KEYS {
        // SAFETY: a COM call on the window's store; key and the empty value outlive it.
        if let Err(err) = unsafe { store.SetValue(key, &raw const empty) } {
            log::debug!("window {hwnd:#x}: taskbar property not taken off: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_copy_has_the_installers_id() {
        assert_eq!(
            for_exe(Path::new(r"C:\Program Files\Arke\arke.exe"), true),
            "Koimsurai.Arke"
        );
    }

    #[test]
    fn another_copy_has_an_id_of_its_own_from_its_path() {
        let portable = for_exe(Path::new(r"D:\Tools\Arke\arke.exe"), false);
        assert!(portable.starts_with("Koimsurai.Arke."), "{portable}");
        assert_ne!(portable, INSTALLED);
        assert_eq!(
            portable,
            for_exe(Path::new(r"d:\tools\ARKE\Arke.exe"), false),
            "the same exe however it is spelled"
        );
        assert_ne!(
            portable,
            for_exe(Path::new(r"D:\Build\target\debug\arke.exe"), false),
            "a build elsewhere is another copy"
        );
        // Windows takes at most 128 characters, without spaces.
        assert!(portable.len() <= 128 && !portable.contains(' '));
    }

    /// A shortcut made in memory only, never saved.
    #[test]
    fn a_shortcut_takes_the_id() {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
        use windows::Win32::UI::Shell::ShellLink;
        let _com = crate::windows::fileops::Com::init().unwrap();
        // SAFETY: COM is initialized above.
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
        assert!(set_for_link(&link, INSTALLED).is_ok());
    }

    #[test]
    fn a_pin_starts_the_exe_alone() {
        let exe = Path::new(r"C:\Program Files\Arke\arke.exe");
        assert_eq!(relaunch_command(exe), r#""C:\Program Files\Arke\arke.exe""#);
        assert!(
            !relaunch_command(exe).contains("--"),
            "never the resident process's flags"
        );
        assert_eq!(icon_resource(exe), r"C:\Program Files\Arke\arke.exe,0");
    }
}
