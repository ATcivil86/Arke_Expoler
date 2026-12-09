//! Arke doesn't run as administrator alone (#451).
//!
//! A program running as administrator that opens a folder while the folder verbs run the command
//! (not Arke's COM class: registrations from before 0.9.2, or a per-machine install where COM
//! refuses the class) starts `arke.exe` as administrator too. Such an Arke hands the folder to the
//! resident Arke as usual, but never becomes the resident Arke itself: with none running it starts
//! again through the desktop shell, whose programs run as the user, and exits
//! (`redirection_guard::relaunch`). When no standard copy can be had (no shell, or the copy the
//! shell started is elevated again) it opens its window as administrator, without residency, and
//! says so in the log. So does an Arke started as another account (an administrator's, typed into
//! the UAC prompt): the shell would start it as the account signed in (#1036).
//!
//! When the shell itself runs as administrator (UAC off, the built-in Administrator account), the
//! whole session is elevated: that is the normal environment there, and Arke starts as usual,
//! resident included.

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::Security::{
    GetLengthSid, GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation,
    TokenUser,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::Owned;

/// The desktop shell, as an elevated Arke sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shell {
    /// No desktop shell window (Explorer isn't running, or another shell replaces it).
    Missing,
    /// The shell runs as administrator too (UAC off, the built-in Administrator account): what it
    /// starts is elevated as well.
    Elevated,
    /// The shell runs as the user: what it starts isn't elevated.
    Standard,
    /// The shell runs as another account than this Arke, not elevated.
    OtherUser,
}

/// What a starting Arke does about running as administrator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Not elevated, or the whole session is (the shell too): start as usual, resident included.
    Normal,
    /// Elevated alone: never become resident; with no resident Arke to hand over to, start again
    /// through the desktop shell and exit.
    Relaunch,
    /// Elevated alone, and a standard copy can't be had: never become resident; open the window
    /// here.
    Standalone(Why),
}

/// Why [`Plan::Standalone`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// This is the copy the shell started, and it is elevated all the same.
    StillElevated,
    /// No desktop shell runs to start the copy (a shell replacement, a service session).
    NoShell,
    /// The shell runs as another account, and so would the copy.
    OtherUser,
}

/// The plan, from whether this process is `elevated`, whether it is the copy a relaunch started
/// (`relaunched`) and the shell. A relaunched copy never relaunches again, so nothing loops.
pub(crate) const fn decide(elevated: bool, relaunched: bool, shell: Shell) -> Plan {
    match (elevated, relaunched, shell) {
        (false, ..) | (true, _, Shell::Elevated) => Plan::Normal,
        (true, true, _) => Plan::Standalone(Why::StillElevated),
        (true, false, Shell::Missing) => Plan::Standalone(Why::NoShell),
        (true, false, Shell::OtherUser) => Plan::Standalone(Why::OtherUser),
        (true, false, Shell::Standard) => Plan::Relaunch,
    }
}

/// [`decide`] for this process; the shell is only looked at when this process is elevated.
pub fn plan() -> Plan {
    if !is_elevated() {
        return Plan::Normal;
    }
    let plan = decide(true, super::redirection_guard::relaunched(), shell());
    if plan == Plan::Normal {
        log::info!("running as administrator like the desktop shell: starting as usual");
    }
    plan
}

/// An elevated Arke ([`plan`] isn't [`Plan::Normal`]) that would become resident: starts again
/// through the desktop shell when that gives a standard copy. `true`: the new copy is starting,
/// this one exits now; `false`: it runs here, without residency (the log says why).
pub fn start_unelevated(plan: Plan) -> bool {
    match plan {
        Plan::Normal => false,
        Plan::Relaunch => match super::redirection_guard::relaunch() {
            Ok(()) => {
                log::info!("started as administrator: started again through the desktop shell");
                true
            }
            Err(err) => {
                log::warn!(
                    "started as administrator, and starting again through the desktop shell \
                     failed ({err}): running without residency"
                );
                false
            }
        },
        Plan::Standalone(why) => {
            log::warn!(
                "started as administrator and no standard copy can be started ({why:?}): running \
                 without residency"
            );
            false
        }
    }
}

/// The desktop shell's state: its window, and whether the process behind it is elevated or runs as
/// another account. A process lets only its own account (and the system) open it, so one that
/// refuses this elevated Arke is another account's. A shell whose token can't be read otherwise
/// counts as standard: the relaunched copy checks again.
fn shell() -> Shell {
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    // SAFETY: no arguments; it only returns a window handle, or null.
    let window = unsafe { GetShellWindow() };
    if window.is_invalid() {
        return Shell::Missing;
    }
    let mut pid = 0u32;
    // SAFETY: a window handle (a stale one only makes the call fail); pid is a valid out pointer.
    if unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) } == 0 || pid == 0 {
        return Shell::Standard;
    }
    // SAFETY: plain call; no pointers.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(process) => process,
        Err(err) if err.code() == ERROR_ACCESS_DENIED.to_hresult() => return Shell::OtherUser,
        Err(_) => return Shell::Standard,
    };
    // SAFETY: OpenProcess returned a new handle that only this function holds.
    let process = unsafe { Owned::new(process) };
    let elevated = process_elevated(*process);
    let theirs = process_user(*process);
    drop(process);
    // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing.
    let ours = process_user(unsafe { GetCurrentProcess() });
    if elevated == Some(true) {
        Shell::Elevated
    } else if theirs.is_some() && ours.is_some() && theirs != ours {
        Shell::OtherUser
    } else {
        Shell::Standard
    }
}

/// The account `process` runs as, as its SID's bytes; `None` when it can't be read.
fn process_user(process: HANDLE) -> Option<Vec<u8>> {
    let mut token = HANDLE::default();
    // SAFETY: process is a valid handle; token is a valid out pointer.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }.ok()?;
    // SAFETY: OpenProcessToken returned a new handle that only this function holds.
    let token = unsafe { Owned::new(token) };
    // A TOKEN_USER followed by its SID (68 bytes at most); u64s keep it aligned.
    let mut buf = [0u64; 16];
    let mut len = 0u32;
    // SAFETY: buf and len are valid for the call, and the length passed is buf's size.
    let read = unsafe {
        GetTokenInformation(
            *token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &raw mut len,
        )
    };
    drop(token);
    read.ok()?;
    // SAFETY: the call filled buf with a TOKEN_USER, which starts it.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    // SAFETY: the SID lies within buf and is valid.
    let size = unsafe { GetLengthSid(sid) } as usize;
    // SAFETY: as above; it is `size` bytes long.
    Some(unsafe { std::slice::from_raw_parts(sid.0.cast::<u8>(), size) }.to_vec())
}

/// Whether this process runs as administrator (its token is elevated).
pub fn is_elevated() -> bool {
    // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing.
    let process = unsafe { GetCurrentProcess() };
    process_elevated(process).unwrap_or(false)
}

/// Whether `process`'s token is elevated; `None` when it can't be read.
fn process_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    // SAFETY: process is a valid handle; token is a valid out pointer.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }.ok()?;
    // SAFETY: OpenProcessToken returned a new handle that only this function holds.
    let token = unsafe { Owned::new(token) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    // SAFETY: the buffer is the TOKEN_ELEVATION above and the length passed is its size.
    let read = unsafe {
        GetTokenInformation(
            *token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut len,
        )
    };
    drop(token);
    read.ok()?;
    Some(elevation.TokenIsElevated != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHELLS: [Shell; 4] = [
        Shell::Standard,
        Shell::Missing,
        Shell::Elevated,
        Shell::OtherUser,
    ];

    /// #1036: an administrator's account typed into the UAC prompt stays the one Arke runs as.
    #[test]
    fn another_accounts_start_is_not_handed_to_the_desktop() {
        assert_eq!(
            decide(true, false, Shell::OtherUser),
            Plan::Standalone(Why::OtherUser)
        );
        // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing.
        let ours = process_user(unsafe { GetCurrentProcess() });
        assert!(ours.is_some_and(|sid| sid.len() >= 12));
    }

    #[test]
    fn a_standard_start_is_left_alone() {
        for relaunched in [false, true] {
            for shell in SHELLS {
                assert_eq!(decide(false, relaunched, shell), Plan::Normal);
            }
        }
    }

    #[test]
    fn an_elevated_start_relaunches_only_when_the_shell_gives_a_standard_copy() {
        assert_eq!(decide(true, false, Shell::Standard), Plan::Relaunch);
        assert_eq!(
            decide(true, false, Shell::Missing),
            Plan::Standalone(Why::NoShell)
        );
        // The copy the shell started is elevated again: never a second relaunch.
        assert_eq!(
            decide(true, true, Shell::Standard),
            Plan::Standalone(Why::StillElevated)
        );
        assert_eq!(
            decide(true, true, Shell::Missing),
            Plan::Standalone(Why::StillElevated)
        );
    }

    /// UAC off or the built-in Administrator: the shell is elevated too, and that is the normal
    /// environment there.
    #[test]
    fn a_session_elevated_as_a_whole_starts_as_usual() {
        assert_eq!(decide(true, false, Shell::Elevated), Plan::Normal);
        assert_eq!(decide(true, true, Shell::Elevated), Plan::Normal);
    }
}
