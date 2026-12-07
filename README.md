<p align="center"><img src="crates/app/assets/brand/arke.svg" width="96" alt="Arke logo"></p>

<h1 align="center">Arke</h1>

<p align="center"><b>A file explorer for Windows that never freezes.</b><br>
GPU-rendered, written in Rust, one small exe.</p>

<p align="center">
  <a href="https://github.com/Koimsurai/Arke/releases"><img src="https://img.shields.io/github/v/release/Koimsurai/Arke?label=download" alt="Latest release"></a>
  <a href="https://github.com/Koimsurai/Arke/actions/workflows/ci.yml"><img src="https://github.com/Koimsurai/Arke/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4" alt="Windows 10 and 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="AGPL-3.0"></a>
</p>

<p align="center"><b>English</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.fr.md">Français</a> · <a href="README.ko.md">한국어</a></p>

<p><b>Download</b> for Windows 10 and 11 · <a href="https://github.com/Koimsurai/Arke/releases">All releases</a></p>

| | x64 | ARM64 |
| --- | --- | --- |
| **Installer** | [arke-setup.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-setup.exe) | [arke-arm64-setup.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-arm64-setup.exe) |
| **Portable** | [arke.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke.exe) | [arke-arm64.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-arm64.exe) |

<p align="center"><img src=".github/assets/preview.png" alt="Arke showing a folder with the preview pane open"></p>

## Why Arke

- **It stays responsive.** Listing, sorting, thumbnails, search and file operations all run off the UI
  thread. An offline network share or a folder with 100,000 files doesn't stop you from scrolling,
  typing or switching tabs.
- **It finds anything, instantly.** Arke keeps a file name index of your local drives, current the
  moment you open it.
- **Big file operations are quick.** 20,000 files go to the Recycle Bin in 0.2 s instead of 47 s in
  File Explorer. Copies and moves can be paused and undone.
- **It's built for many folders at once.** Tabs in a vertical sidebar, workspaces, and two panes that
  browse in sync or compare their contents.
- **It's safe with your system.** No telemetry, and nothing in Windows changes unless you ask for it
  ([what can change, and how it is undone](docs/system-changes.md)). Shell extensions from other
  programs run in a separate process, so a buggy one can't take Arke down.

If Arke is useful to you, a ⭐ on GitHub helps other people find it.

Arke was featured in [Ruan Yifeng's tech weekly #420](https://www.ruanyifeng.com/blog/2026/11/weekly-issue-420.html) and is listed in [awesome-rust](https://github.com/rust-unofficial/awesome-rust), [awesome-gpui](https://github.com/zed-industries/awesome-gpui) and on [AlternativeTo](https://alternativeto.net/software/arke/about/).

## Features

<table>
  <tr>
    <td width="50%"><img src=".github/assets/split-view.png" alt="A tab split into two panes, details on the left and icons on the right"></td>
    <td width="50%"><img src=".github/assets/context-menu.png" alt="Arke's context menu"></td>
  </tr>
  <tr>
    <td>Split any tab into two panes that browse in sync or compare their contents.</td>
    <td>A fast context menu of its own, with the full Windows menu one click away.</td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/assets/quick-look.png" alt="Quick Look showing a Markdown file"></td>
    <td width="50%"><img src=".github/assets/properties.png" alt="Arke's Properties window for a folder"></td>
  </tr>
  <tr>
    <td>Quick Look (Space) shows Markdown the way GitHub does, and images, PDF, Office files and code.</td>
    <td>A Properties window of its own (Alt+Enter) that shows where a folder's space goes.</td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/assets/icons-light.png" alt="Icons view in the light theme"></td>
    <td width="50%"><img src=".github/assets/themes.png" alt="Theme and accent color settings"></td>
  </tr>
  <tr>
    <td>Details, icons, columns and Photos views, with a preview pane for most kinds of files.</td>
    <td>Light, dark and dark gray themes, accent colors, and a background tint or image.</td>
  </tr>
</table>

- **Views**: Details, icons, columns, and a Photos view that lays pictures out at their own shapes,
  none cropped. Each folder remembers its own.
- **Layout editor**: drag the toolbar's buttons and the sidebar's sections right on the window, and
  hide what you don't use.
- **Preview**: images, camera raw files, PDF, Office, Markdown, code, archives, videos and audio.
- **Search**: as you type, in a folder or the whole computer, with filters for type, size and date, and
  inside files ([search syntax](docs/search.md)).
- **Files**: a queue you can pause, undo and redo, batch rename, and a shelf for collecting files.
- **Places**: network shares that fail fast when offline, OneDrive status, phones, SFTP and WebDAV
  (experimental), and zip, 7z, tar and RAR archives.
- **Windows**: optionally opens folders instead of File Explorer, and scripts and launchers can talk to
  it ([integration](docs/integration.md)).
- **Keyboard and screen readers**: everything can be reached from the keyboard, every shortcut can be
  changed ([keyboard guide](docs/keyboard.md)), and it works with screen readers (checked with NVDA).

[All features](docs/features.md) · [Changelog](CHANGELOG.md)

## Performance

<p align="center"><img src=".github/assets/responsive.gif" alt="Arke opening a folder with 100,000 files, scrolling, re-sorting and filtering it at once, then reporting an offline server within a second while browsing goes on (real time)"></p>

<p align="center"><img src=".github/assets/search-compare.gif" alt="Searching all of C: for one file in File Explorer, Files and Arke (3× speed; the timer shows real seconds)"></p>

<p align="center"><img src=".github/assets/delete-compare.gif" alt="Sending the same folder of 20,000 files (2.48 GB) to the Recycle Bin: Arke in 0.2 s, File Explorer in 47.3 s, then restoring it from the Recycle Bin (5× speed; the timers show real seconds)"></p>

| | Arke | For comparison |
| --- | --- | --- |
| Build the whole-disk index from scratch (about 4 million files) | about 10 s, about 130 MB of memory afterwards | Everything 1.4.1: 21 s, about 400 MB |
| Find one file anywhere on C: | results appear as you type | Files 4.3: about 26 s · File Explorer: no result after 30 s* |
| Open a folder with 100,000 files | about 0.7 s, 128 MB | File Pilot 0.8.5: 1.0–1.4 s, 563 MB · File Explorer: 2–3 s |
| Send 20,000 files (2.48 GB) to the Recycle Bin | 0.2 s | File Explorer: 47.3 s |

\* Outside the folders Windows Search indexes; inside them, File Explorer is much faster.
[How this was measured](docs/benchmarks.md)

## Install

Both downloads are the same Arke, with the same features and updates:

- **Installer**: adds Arke to the Start menu and to Settings › Apps, for your account without
  administrator approval, or for all users.
- **Portable**: a single exe that runs from any folder. Settings › About and updates › **Remove Arke
  from this PC** removes it.

With [Scoop](https://scoop.sh), which then keeps it up to date:

```bash
scoop bucket add arke https://github.com/Koimsurai/scoop-bucket
scoop install arke/arke
```

Arke checks GitHub for a new version about once an hour and installs only files signed with its own
key. The exes aren't code-signed for Windows, so SmartScreen may ask for confirmation the first time.

## FAQ

<details>
<summary><b>Does AGPL affect me if I just use it, at home or at work?</b></summary>

No. The license only adds obligations when you distribute a modified Arke (or offer it over a
network); using it, including inside a company, carries none.

</details>

<details>
<summary><b>What does it change on my system, and how do I remove it?</b></summary>

Nothing unless you ask. The installer, the optional search service and the optional "Open folders in
Arke" setting write to the registry, and each is undone when you remove it or turn it off.
[What Arke changes on your system](docs/system-changes.md) lists every key and file. Settings › About
and updates › **Remove Arke from this PC** removes it all.

</details>

<details>
<summary><b>Why does SmartScreen or my antivirus warn about it?</b></summary>

The exes aren't code-signed, and a new unsigned exe has no reputation with SmartScreen. Each release
comes with SHA-256 checksums and a VirusTotal scan, `gh attestation verify arke-<version>.exe -R
Koimsurai/Arke` confirms that an exe was built by this repository's release workflow, and you can
build it from source yourself.

Some antivirus software blocks each new version until you allow it. If it stops the new version after
an update, Arke puts the version you had back and says so; allow `arke.exe` and update again.

</details>

<details>
<summary><b>Will there be a Linux or macOS version?</b></summary>

Not yet. `crates/core` is mostly platform-independent, but the parts that make Arke fast on Windows
(the MFT index, shell integration) are Windows-specific. Tell me in an issue what you'd need.

</details>

## What Arke won't do

These come up often and are settled; [the reasons and what to use instead](docs/what-arke-wont-do.md).

- **Plugins that run inside Arke.** Other programs work with it through the
  [integration API](docs/integration.md).
- **Put code into other programs**, such as replacing their Open and Save dialogs.
- **Run as administrator on its own.** Only the operation that needs it asks.
- **Special support for a single program.**
- **Network access you didn't ask for**, or telemetry.
- **A web browser** inside Arke.
- **A setting for every preference**, or **anything that makes Arke slower**.
- **Pull requests**, until around 1.0.

## Feedback

**Settings › About and updates › Report a problem** fills in an issue with your versions, the main
settings and the latest log lines, with your account, computer, server and file names taken out. If
Arke won't start, the log is `%LOCALAPPDATA%\Arke\arke.log`. Ideas and wording corrections are welcome
as [issues](https://github.com/Koimsurai/Arke/issues) too.

## Building from source

You need Windows 10 or 11, the MSVC build tools and rustup.

```bash
cargo arke                     # run
cargo nextest run --workspace  # tests
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the conventions and the release process,
[docs/architecture.md](docs/architecture.md) how the code is laid out.

## Privacy

Arke doesn't collect or send any data about you or your files. It goes online only to check GitHub for
a new version (can be turned off), to download one, and to reach the network locations you open
yourself ([details](docs/system-changes.md#network-access)).

## Acknowledgements

Arke is built on [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), the UI framework
of the Zed editor. The search syntax follows [Everything](https://www.voidtools.com/), the look owes a
lot to the [Files](https://files.community/) app, and the tab sidebar is a nod to the Arc browser.
Thanks to the [LINUX DO](https://linux.do) community.

The name comes from Greek myth: Arke is the twin sister of Iris, both winged messengers.

## License

[AGPL-3.0](LICENSE). Third-party notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), the
dependencies' license texts in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
