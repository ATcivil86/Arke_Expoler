# What Arke changes on your system

Nothing unless you ask. This page lists what each choice changes and how it is undone.

## Files and shortcuts

- Settings live in `%APPDATA%\Arke`; the search index, the log and downloaded updates in
  `%LOCALAPPDATA%\Arke`.
- "Start when I sign in to Windows" is a shortcut in your Startup folder, and "Show Arke in the Start
  menu" one in your Start menu folder.
- Passwords for SFTP and WebDAV locations go to Windows Credential Manager, and only when you tick
  "Remember".

## The installer

The installer, if you use it, adds the uninstall entry Windows lists in Settings › Apps, for your
account, or for all users when you install it there. Only an all-users install asks for administrator
approval; it also writes the COM class described below.

## The search service

Settings › Search › Live updates installs a small Windows service, with administrator approval. It
reads only the file system's change journal and master file table, never file contents, and never
reports names inside other users' profile folders. Windows keeps it under
`HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\ArkeIndex`. You can remove it from the same
place.

## Open folders in Arke

The optional "Open folders in Arke" setting makes Arke the folder handler for your Windows account.

**For your account**, under `HKEY_CURRENT_USER\Software\Classes`: the `open` and `explore` verbs of
`Folder`, so every folder the shell opens ("Show in folder" of browsers and editors included) starts
Arke instead of File Explorer. Whatever Arke can't show, such as Control Panel, is handed straight to
File Explorer. Only with "Win+E and the File Explorer icon open Arke too", the Win+E handler as well.

**For programs running as administrator**, such as Task Manager's "Open file location": they don't
read per-user registrations, so turning the setting on also asks once for administrator approval to
register Arke's folder-open COM class under `HKEY_LOCAL_MACHINE\Software\Classes` (`CLSID` and `AppID`
`{8F3B6C21-4E7A-4D2B-9C5E-A1D04F7E3340}`, with "run as the signed-in user", so Arke never runs as
administrator). Declined, only those programs keep using File Explorer.

**Undoing it.** Whatever was there before is saved to `%APPDATA%\Arke\folder-handler-backup.json` and
put back exactly when you turn the setting off or run `arke --restore-explorer`. Turning it off or
removing Arke asks to remove the COM class again.

Arke also keeps watching for new File Explorer windows for the cases the registration can't reach,
such as `explorer.exe /select,...`. On PCs where Windows sends Win+E straight to File Explorer without
asking the registration (a change Windows has been rolling out since late 2026), Arke takes Win+E with
a keyboard hook while it runs in the background: it only reacts to E while a Windows key is held and
records nothing.

## Network access

Arke goes online only to check GitHub for a new version (about once an hour, can be turned off in
Settings › About and updates), to download one, and to reach the network shares, SFTP and WebDAV
locations you open yourself.

If GitHub is slow or blocked where you are, Settings › About and updates › Download route sends update
checks and downloads through a mirror (an `https://` address put in front of GitHub's) or an HTTP
proxy (`host:port`) you choose. Arke ships none of its own and uses one only if you type it in.
Whoever runs it sees your IP address and which Arke version you check for or download; nothing else
goes through it. When it fails, Arke asks GitHub directly and says so under the setting. Arke installs
only downloads signed with its own key, so a mirror or proxy can't slip in a changed or older version.

## Removing Arke

Settings › About and updates › **Remove Arke from this PC**. It turns off "Open folders in Arke" and
puts the previous folder handler back, removes the search service if you installed it (Windows asks
for administrator approval for that part), the shortcuts, saved SFTP and WebDAV passwords, the jump
list, `%LOCALAPPDATA%\Arke`, `%APPDATA%\Arke` (unless you tick "Keep my settings") and finally the exe
itself, then shows what it removed.

From a terminal or a script: `arke --uninstall`, with `--keep-settings`, `--quiet` (no dialogs, only
the administrator prompt) or `--dry-run` (only lists what it would remove). Installed with Scoop?
`arke --uninstall` leaves the exe to it; remove it with `scoop uninstall arke`.

Removing Arke by hand instead? Turn "Open folders in Arke" off (or run `arke --restore-explorer`)
**before** deleting the exe, so folders keep opening in File Explorer.
