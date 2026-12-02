//! GPUI tests: checks over the source: design tokens, UI text and which layer code is in.

use super::*;

/// Design system check: outside `theme.rs` (arke-ui), no literal colors or ad hoc radii, shadows,
/// font sizes or Tailwind-style spacing shortcuts, in the app or the widgets. Everything goes
/// through `theme` tokens. Test code (`tests.rs`, `tests/`) is exempt.
#[test]
fn ui_code_uses_theme_tokens() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let sources = rust_sources(&crates.join("app").join("src"))
        .into_iter()
        .filter(|(name, _)| name != "tests.rs" && !name.starts_with("tests/"))
        .map(|(name, path)| (format!("app/{name}"), path))
        .chain(
            rust_sources(&crates.join("ui").join("src"))
                .into_iter()
                .filter(|(name, _)| name != "theme.rs")
                .map(|(name, path)| (format!("ui/{name}"), path)),
        );
    let forbidden = [
        ("rgb(0x", "literal color: use a theme semantic color"),
        ("rgba(0x", "literal color: use a theme semantic color"),
        ("hsla(", "literal color: use a theme semantic color"),
        (".rounded_", "radius: use .rounded(theme::R_*)"),
        (".shadow_sm(", "shadow: use theme::elev_*"),
        (".shadow_md(", "shadow: use theme::elev_*"),
        (".shadow_lg(", "shadow: use theme::elev_*"),
        ("text_size(px(", "font size: use theme::FS_*"),
    ];
    let spacing = [
        "gap_", "px_", "py_", "pl_", "pr_", "pt_", "pb_", "mx_", "my_", "ml_", "mr_", "mt_", "mb_",
        "p_", "m_",
    ];
    let mut problems = Vec::new();
    for (name, path) in sources {
        let source = std::fs::read_to_string(&path).unwrap();
        for (no, line) in source.lines().enumerate() {
            for (pattern, why) in forbidden {
                if line.contains(pattern) {
                    problems.push(format!("{name}:{} {why}: {}", no + 1, line.trim()));
                }
            }
            // Shortcuts like `.gap_2()`: an underscore followed by a digit.
            for prefix in spacing {
                let needle = format!(".{prefix}");
                if let Some(at) = line.find(&needle)
                    && line[at + needle.len()..].starts_with(|c: char| c.is_ascii_digit())
                {
                    problems.push(format!(
                        "{name}:{} spacing: use theme::S_*: {}",
                        no + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// i18n checks:
/// 1. No hard-coded UI text (string literals with CJK characters); it belongs in `locales/*.yml`.
///    Developer-facing text (comments, logs, assertions, panic messages) and tests are exempt.
/// 2. Every locale key used in code, tests in `tests/` included, exists in the yml for every
///    language.
#[test]
#[expect(clippy::too_many_lines, reason = "checks every locale key in one pass")]
fn ui_text_comes_from_locales() {
    use std::collections::{BTreeMap, BTreeSet};
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let is_cjk = |c: char| matches!(c, '\u{3000}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}');
    let dev_only = [
        "log::",
        "debug_assert",
        "assert!",
        "assert_eq!",
        "panic!",
        "expect(",
    ];
    let mut hardcoded = Vec::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut defined: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for krate in ["app", "core", "formats", "platform", "ui"] {
        let dir = crates.join(krate);
        for (name, path) in rust_sources(&dir.join("src")) {
            if name == "tests.rs" {
                continue;
            }
            // Test code may spell out the text it expects; its keys must still exist.
            let test_code = name.starts_with("tests/");
            let source = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = source.lines().collect();
            let mut in_dev_macro = false;
            // `tn!(` ended the previous line, so the key is this line's first literal.
            let mut counted_key_next = false;
            for (no, line) in lines.iter().enumerate() {
                let trimmed = line.trim_start();
                // A trailing `#[cfg(test)] mod tests` counts as test code.
                if trimmed.starts_with("#[cfg(")
                    && trimmed.contains("test")
                    && lines
                        .get(no + 1)
                        .is_some_and(|l| l.trim_start().starts_with("mod "))
                {
                    break;
                }
                if trimmed.starts_with("//") {
                    continue;
                }
                if dev_only.iter().any(|m| line.contains(m)) {
                    in_dev_macro = !line.trim_end().ends_with(';');
                    continue;
                }
                if in_dev_macro {
                    in_dev_macro = !line.trim_end().ends_with(';');
                    continue;
                }
                let code = line.split(" // ").next().unwrap_or(line);
                // String literals.
                let mut rest = code;
                while let Some(start) = rest.find('"') {
                    let after = &rest[start + 1..];
                    let Some(end) = after.find('"') else { break };
                    let literal = &after[..end];
                    if !test_code && literal.chars().any(is_cjk) {
                        hardcoded.push(format!("{krate}/{name}:{} {literal}", no + 1));
                    }
                    // A key prefix ("op.", to match keys by) is no key.
                    let key_like = literal.contains('.')
                        && !literal.ends_with('.')
                        && !literal.contains(['/', ' ', '{'])
                        && literal.chars().all(|c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.'
                        });
                    let before = rest[..start].trim_end();
                    // Counted messages (`tn!`) need both forms.
                    let counted = before.ends_with("tn!(")
                        || (counted_key_next && before.is_empty() && rest.len() == code.len());
                    let in_t = before.ends_with("t!(");
                    let dynamic = ["op.", "type.", "place.", "drive."]
                        .iter()
                        .any(|p| literal.starts_with(p));
                    if key_like && counted {
                        used.insert(format!("{literal}_one"));
                        used.insert(format!("{literal}_other"));
                    } else if key_like && (in_t || dynamic) {
                        used.insert(literal.to_owned());
                    }
                    rest = &after[end + 1..];
                }
                counted_key_next = code.trim_end().ends_with("tn!(");
            }
        }
        // arke-ui and arke-platform have no strings of their own: the app hands them the few
        // they show, and words the platform's errors itself.
        if dir.join("locales").is_dir() {
            read_locale_keys(&dir.join("locales"), &mut defined);
        }
    }
    assert!(
        hardcoded.is_empty(),
        "UI text hard-coded in source:\n{}",
        hardcoded.join("\n")
    );
    let languages: BTreeSet<String> = ["en", "zh-TW", "zh-CN", "ja", "de", "es", "pt-BR"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let missing: Vec<String> = used
        .iter()
        .filter(|k| {
            defined
                .get(*k)
                .is_none_or(|langs| !languages.is_subset(langs))
        })
        .cloned()
        .collect();
    assert!(
        missing.is_empty(),
        "keys missing from the locale files (or missing a language): {missing:?}"
    );
    let incomplete: Vec<&String> = defined
        .iter()
        .filter(|(_, langs)| !languages.is_subset(langs))
        .map(|(k, _)| k)
        .collect();
    assert!(
        incomplete.is_empty(),
        "keys missing a language: {incomplete:?}"
    );
}

/// Layer checks over every crate's source (`crates/*/src`, `tools/*/src`):
/// 1. The app reaches the operating system through `arke-platform` or its own `platform/` glue:
///    elsewhere it names neither the `windows` crate nor `platform::windows`, so a port to another
///    system has one place to look. Modules that only exist on Windows are listed as exceptions.
/// 2. Modules are `foo.rs` beside `foo/`: no `#[path]` (`mod_module_files` rules out `mod.rs`).
/// 3. NUL-terminated UTF-16 for the Windows API comes from `arke_core::wide`, not another copy.
/// 4. Nothing starts PowerShell but "Open in Terminal": it is slow to start, and some antivirus
///    blocks it, which failed tests that used it to hold a file open.
#[test]
fn code_stays_in_its_layer() {
    // Declared under `#[cfg(windows)]` (or testing Windows behavior) and calling the Windows layer
    // directly by nature: the uninstaller, the legacy tools, the conversion of the windows crate's
    // error, and tests of the Windows code.
    const WINDOWS_ONLY: &[&str] = &[
        "app/legacy_tools.rs",
        "app/uninstall.rs",
        "app/shell.rs",
        "app/tests/live_preview_save.rs",
        "app/tests/live_recycle.rs",
        "app/tests/virtual_drop.rs",
    ];
    // "Open in Terminal" starts the user's PowerShell; that is the feature, not a helper.
    const STARTS_POWERSHELL: &str = "app/platform/windows.rs";
    let sources = workspace_sources();
    let mut problems = Vec::new();
    for (name, path) in &sources {
        // This file spells out the patterns it looks for.
        if name == "app/tests/source_checks.rs" {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        let shared_app = name.starts_with("app/")
            && !name.starts_with("app/platform")
            && !WINDOWS_ONLY.contains(&name.as_str());
        let lines: Vec<&str> = source.lines().collect();
        let mut utf16_before = false;
        for (no, line) in lines.iter().enumerate() {
            let code = line.split("//").next().unwrap_or(line);
            let mut problem = |why: &str| {
                problems.push(format!("{name}:{} {why}: {}", no + 1, line.trim()));
            };
            if shared_app && names_windows_crate(code) {
                problem("the windows crate outside platform/: call arke-platform");
            }
            if shared_app && code.contains("platform::windows::") {
                problem("platform::windows outside platform/: add a neutral facade");
            }
            if code.trim_start().starts_with("#[path") {
                problem("#[path]: name the file after its module");
            }
            if (code.contains("Command::new(\"powershell") || code.contains("Command::new(\"pwsh"))
                && name != STARTS_POWERSHELL
            {
                problem("PowerShell: use another process");
            }
            let utf16 = code.contains("encode_wide()") || code.contains("encode_utf16()");
            let nul = ["once(0)", "chain([0])", "chain(Some(0))", "chain([0u16])"]
                .iter()
                .any(|n| code.contains(n));
            let collected = code.contains(".collect")
                || lines
                    .get(no + 1)
                    .is_some_and(|next| next.trim_start().starts_with(".collect"));
            let copy = nul && collected && (utf16 || utf16_before);
            if name != "core/wide.rs"
                && (copy || (code.contains("fn wide(") && code.contains("Vec<u16>")))
            {
                problem("a copy of wide(): use arke_core::wide");
            }
            utf16_before = utf16;
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// The controls that stay local ("file function"), each with why it isn't a component.
const STAYS_LOCAL: &[&str] = &[
    // The list's check boxes show only on hover or while something is checked, inside the
    // row's own hit area (the row takes the click); Checkbox draws a box that is always there.
    "explorer/checks.rs item_checkbox",
    "explorer/checks.rs header_checkbox",
    // Groups of components laid out for one bar (the context bar's chip and toggles, the
    // folder's and the selection's buttons): the controls inside are Button, Toggle and
    // IconButton.
    "explorer/compare.rs render_compare_chip",
    "explorer/compare.rs render_dual_toggles",
    "explorer/view.rs render_folder_buttons",
    "explorer/view.rs add_selection_buttons",
    // Shorthands for `view::ghost_button_inked`, which draws an IconButton.
    "explorer/view.rs ghost_button",
    "explorer/view.rs ghost_button_turned",
    "explorer/view.rs ghost_button_signal",
    // The context menu's rows carry access-key underlines, a pin that shows on hover, and
    // submenus that open after a pause; MenuRow is the same look without them.
    "explorer/menu.rs pin_button",
    "explorer/menu.rs render_menu_row",
    // The top bar's operations button: a progress ring while something runs, a check when
    // it is done, a dot when something finished out of sight.
    "explorer/op_view.rs button",
    // Shorthands for `op_view::text_button`, which draws a subtle Button.
    "explorer/op_view.rs failures_toggle",
    "explorer/op_view.rs clear_button",
    "explorer/op_view.rs cancel_button",
    "explorer/op_view.rs retry_button",
    "explorer/op_view.rs elevate_button",
    "explorer/op_view.rs undo_button",
    "explorer/op_view.rs redo_button",
    "explorer/op_view.rs pause_button",
    // Names the › for screen readers and hands it to `chevron`, which draws an IconButton.
    "explorer/path_bar.rs chevron_button",
    // A slide of a presentation, not a control.
    "explorer/preview/office.rs slide_card",
    "explorer/preview/office.rs slide_card_at",
    // The video player's controls are drawn on the video, in its own colors (the video
    // tokens), whatever the theme.
    "explorer/preview/video.rs player_button",
    // Quick Look's zoom readouts are pills floating over the preview (R_FULL, overlay),
    // a number that resets the zoom when clicked.
    "explorer/preview/quick_look.rs doc_zoom_chip",
    "explorer/preview/quick_look.rs zoom_chip",
    // The search box's scope: a part of the text box, not a button beside it.
    "explorer/scope.rs render_scope_chip",
    "page_filter.rs scope_chip",
    // A list of failures in a toast, not a card component.
    "explorer/view.rs failure_list_card",
    // The other pane's button carries that pane's accent edge (signal_line and signal_wash)
    // to say which pane it acts on.
    "explorer/view.rs peer_button",
    // The window's buttons: the system takes their clicks (for maximize's snap layouts),
    // and maximized they reach the screen's edge and corner (`caption.rs`).
    "explorer/view.rs caption_buttons",
    // Home's cards are tiles you open, drag and reorder: their own surface and sizes.
    "home.rs card_label",
    "home.rs card_actions",
    "home.rs quick_card",
    "home.rs place_card",
    // Radio choices in a row, the chosen one filled with the accent (drive letters,
    // protocol): no component has that look.
    "net_dialog.rs chip",
    // Properties' cards report their height for the window's two-column layout, and their
    // rows are aligned label and value columns.
    "properties.rs card",
    "properties.rs general_card",
    "properties.rs time_card",
    "properties.rs security_card",
    "properties.rs space_card",
    "properties.rs space_card_counting",
    // Navigation rows at the sidebar's foot (Home, Settings): a sidebar row's look, with the
    // current place's selection.
    "workspace/home_page.rs render_home_button",
    "workspace/settings_panel.rs render_settings_button",
    // The collapsed sidebar's rail: square buttons the rail's width, named on hover.
    "workspace/rail.rs rail_button",
    "workspace/rail.rs sidebar_toggle",
    // Settings sections and rows built from the components (Card, Switch, Button and the
    // dropdown); `card` and `wrapping_card` are a settings row, not the Card component.
    "workspace/report_page.rs report_card",
    "workspace/settings_panel/files.rs single_click_card",
    "workspace/settings_panel/appearance.rs tabs_card",
    "workspace/settings_panel/files.rs preview_card",
    "workspace/settings_panel/rows.rs card",
    "workspace/settings_panel/rows.rs wrapping_card",
    "workspace/settings_panel/appearance.rs font_card",
    "workspace/settings_panel/sorting.rs folder_views_card",
    "workspace/settings_panel/search_page.rs search_history_card",
    "workspace/update_page.rs update_card",
    // Columns as toggled chips filled with the accent: no component has that look.
    "workspace/settings_panel/sorting.rs column_toggles",
    // Shorthands for `switch_with`, which draws the Switch component.
    "workspace/settings_panel/rows.rs switch",
    "workspace/settings_panel/rows.rs flyout_switch",
    // The dragged tab beside the pointer: a drag preview, not a control.
    "workspace/tabghost.rs ghost_chip",
    // As tall as the tab strip and narrower than any IconButton (24 by 32).
    "workspace/tabstrip.rs strip_scroll_button",
    // The first-run card in the window's corner, and its keys.
    "workspace/welcome.rs welcome_card",
    "workspace/welcome.rs card_keys",
];
/// What drawing through a component looks like in a function's body.
const COMPONENTS: &[&str] = &[
    "components::",
    "Button::new",
    "IconButton::new",
    "Toggle::new",
    "Switch::",
    "Checkbox::new",
    "Card::new",
    "MenuRow::new",
    "Keycap::new",
    "Segmented::new",
    "segment(",
    "Link::new",
    "Dropdown::new",
    "DropdownOption::new",
    "Dialog::new",
];
/// The words of a control's name.
const WORDS: &[&str] = &[
    "button",
    "btn",
    "toggle",
    "switch",
    "checkbox",
    "card",
    "chip",
    "menu_row",
    "dialog_button",
    "keycap",
    "segment",
];
/// What a function that draws returns.
const ELEMENTS: &[&str] = &["Div", "AnyElement", "IntoElement", "Stateful", "Svg"];

/// Controls come from `arke_ui::components` (`docs/design.md`): a function in the app named like
/// a control (`...button`, `...toggle`, `...switch`, `...checkbox`, `...card`, `...chip`,
/// `...menu_row`, `...dialog_button`, `...keycap`, `...segment`) that returns an element draws
/// one of the components, or is listed in `STAYS_LOCAL` with the reason it stays local. A new
/// local copy of a control fails here; so does a listed one that is gone (take it off the list).
/// Test code (`tests.rs`, `tests/`, a trailing `mod tests`) is exempt.
#[test]
fn controls_come_from_the_components() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (name, path) in rust_sources(&dir) {
        if name == "tests.rs" || name.starts_with("tests/") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = source.lines().collect();
        for (no, line) in lines.iter().enumerate() {
            let code = line.trim_start();
            if code.starts_with("#[cfg(")
                && code.contains("test")
                && lines
                    .get(no + 1)
                    .is_some_and(|l| l.trim_start().starts_with("mod "))
            {
                break;
            }
            let Some(function) = control_fn_name(code, WORDS) else {
                continue;
            };
            // The signature runs to the line that opens the body.
            let opens = (no..lines.len())
                .find(|&i| lines[i].trim_end().ends_with('{') || lines[i].trim_end().ends_with(';'))
                .unwrap_or(no);
            let signature = lines[no..=opens].join(" ");
            let returns = signature.split_once("->").map_or("", |(_, r)| r);
            if !ELEMENTS.iter().any(|e| returns.contains(e)) {
                continue;
            }
            let entry = format!("{name} {function}");
            if STAYS_LOCAL.contains(&entry.as_str()) {
                seen.insert(entry);
                continue;
            }
            // The body ends at the closing brace at the function's indentation.
            let indent = line.len() - code.len();
            let closes = (opens + 1..lines.len())
                .find(|&i| {
                    lines[i].trim() == "}" && lines[i].len() - lines[i].trim_start().len() == indent
                })
                .unwrap_or(lines.len());
            let body = lines[opens + 1..closes].join("\n");
            if !COMPONENTS.iter().any(|c| body.contains(c)) {
                problems.push(format!(
                    "app/{name}:{} {function}: draw it with arke_ui::components, or list it in \
                     STAYS_LOCAL with the reason it stays local",
                    no + 1
                ));
            }
        }
    }
    for entry in STAYS_LOCAL {
        if !seen.contains(*entry) {
            problems.push(format!(
                "{entry}: listed as staying local, but there is no such control: take it off the \
                 list"
            ));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// The name of the function `code` (a line, indentation removed) declares, when it is named like
/// a control: one of `words` in it.
fn control_fn_name<'a>(code: &'a str, words: &[&str]) -> Option<&'a str> {
    if code.starts_with("//") {
        return None;
    }
    let at = code.find("fn ")?;
    // `fn` as a word: at the start, or after `pub(crate) `, `const ` and the like.
    if at > 0 && !code[..at].ends_with(' ') {
        return None;
    }
    let rest = &code[at + 3..];
    let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))?;
    let name = &rest[..end];
    let declares = rest[end..].starts_with(['(', '<']);
    (declares && words.iter().any(|w| name.contains(w))).then_some(name)
}

/// Arke's code isn't written for one third party: no source, tests included, names a particular
/// sync client or office suite, let alone checks for one by name (a sync provider's name, a
/// ProgID). What a fix does for one program it does for every program that behaves the same way
/// (#319). The names are spelled in pieces so that this file doesn't name them either.
#[test]
fn no_code_is_written_for_one_third_party() {
    // A word that starts with the one (`C:\Name`, `Name.Docx.6`, `NameCloudProvider`), the other
    // anywhere.
    let (prefix, anywhere) = (["w", "ps"].concat(), ["king", "soft"].concat());
    let mut problems = Vec::new();
    for (name, path) in workspace_sources() {
        let source = std::fs::read_to_string(&path).unwrap();
        for (no, line) in source.lines().enumerate() {
            let lower = line.to_lowercase();
            let named = lower.contains(anywhere.as_str())
                || lower
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| word.starts_with(prefix.as_str()));
            if named {
                problems.push(format!(
                    "{name}:{} names one third party: {}",
                    no + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// Every crate's and tool's Rust source (`crates/*/src`, `tools/*/src`), named `crate/path`.
fn workspace_sources() -> Vec<(String, PathBuf)> {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut sources = Vec::new();
    for group in ["crates", "tools"] {
        for entry in std::fs::read_dir(workspace.join(group)).unwrap() {
            let dir = entry.unwrap().path();
            let src = dir.join("src");
            if src.is_dir() {
                let krate = dir.file_name().unwrap().to_string_lossy().into_owned();
                sources.extend(
                    rust_sources(&src)
                        .into_iter()
                        .map(|(name, path)| (format!("{krate}/{name}"), path)),
                );
            }
        }
    }
    sources
}

/// Whether `code` names the `windows` or `windows_core` crate (`windows::Win32::...`,
/// `::windows::core::...`), not a module of that name (`platform::windows::...`) or another
/// crate ending in it (`gpui_windows::...`).
fn names_windows_crate(code: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    ["windows::", "windows_core::"].iter().any(|needle| {
        code.match_indices(needle).any(|(at, _)| {
            let before = &code[..at];
            match before.strip_suffix("::") {
                Some(path) => !path.ends_with(ident),
                None => !before.ends_with(|c: char| ident(c) || c == ':'),
            }
        })
    })
}

/// Every place that takes file drags does what the drop policy (`explorer/drop_policy.rs`) says,
/// through the one helper in `explorer/dnd.rs` (`TakesDrops::drop_target`): a place describes
/// itself there and nothing else. So outside those two files (and `explorer/dnd/`), no code:
/// 1. takes a file drag in a drop handler (`on_drop` with `DraggedFiles` or `ExternalPaths`);
/// 2. decides whether a place takes a drag (`can_drop`);
/// 3. highlights a place for a file drag (`drag_over` or `group_drag_over` of `DraggedFiles` or
///    `ExternalPaths`);
/// 4. calls a decider the policy replaced, by its old name.
///
/// Drops of the drags that carry no files (tabs, favorites, Home cards, menu rows reordering)
/// stay their places' own: they are reorders, not drops of files. There is no other exception.
#[test]
fn every_file_drop_asks_the_drop_policy() {
    const DROP_CODE: &[&str] = &["app/explorer/dnd.rs", "app/explorer/drop_policy.rs"];
    const FILE_DRAGS: [&str; 2] = ["DraggedFiles", "ExternalPaths"];
    // The per-surface decisions `decide()` replaced.
    const REPLACED: &[&str] = &[
        "drop_is_move(",
        "drop_links(",
        "external_effect(",
        "accepts_drop(",
        "report_drop_target(",
        "report_external_target(",
        "drop_external_into(",
        "drop_into(",
        "drop_files_to_pin(",
        "drop_external_to_pin(",
        "pindrop::inserting(",
        "drop_target_at(",
    ];
    let mut problems = Vec::new();
    for (name, path) in workspace_sources() {
        // This file spells out the patterns it looks for.
        if name == "app/tests/source_checks.rs"
            || DROP_CODE.contains(&name.as_str())
            || name.starts_with("app/explorer/dnd/")
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = source.lines().collect();
        let code_of = |line: &str| line.split("//").next().unwrap_or(line).to_owned();
        for (no, line) in lines.iter().enumerate() {
            let code = code_of(line);
            let mut problem = |why: &str| {
                problems.push(format!("{name}:{} {why}: {}", no + 1, line.trim()));
            };
            if code.contains(".can_drop(") {
                problem("can_drop: describe the place to dnd's drop_target instead");
            }
            for drag in FILE_DRAGS {
                if code.contains(&format!("drag_over::<{drag}>"))
                    || code.contains(&format!("drag_over::<gpui::{drag}>"))
                {
                    problem("a file drag's highlight: the drop policy's, through drop_target");
                }
                // A drop handler names what it takes as its closure's argument's type, on the
                // line of `on_drop` or one of the two after it.
                let handler = code.contains(&format!("on_drop::<{drag}>"))
                    || (code.contains("on_drop(")
                        && lines[no..(no + 3).min(lines.len())].iter().any(|l| {
                            let l = code_of(l);
                            l.contains(&format!(": &{drag}"))
                                || l.contains(&format!(": &gpui::{drag}"))
                                || l.contains(&format!(": &crate::explorer::{drag}"))
                        }));
                if handler {
                    problem("a drop of files: the drop policy's, through drop_target");
                }
            }
            for old in REPLACED {
                let called = code.match_indices(old).any(|(at, _)| {
                    // Not the end of a longer name (`drop_for_test(`).
                    code[..at]
                        .chars()
                        .next_back()
                        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
                });
                if called {
                    problem("a decider the drop policy replaced");
                }
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
