//! Arke's own Properties window (Alt+Enter, "Properties" in the menus).
//!
//! One scrolling page in a window of its own (several can be open), built like the main window:
//! the same material and title bar, cards like the settings page. From the top: what the item is
//! (a picture or icon, the name, a line or two about it), quick actions, then cards for the
//! general facts, the times, attributes and security, and, for folders, drives and several items,
//! where the space goes. Everything applies the moment it is changed, nothing is written that the
//! user did not change, and a failure shows under the thing that failed. The pages only Windows
//! has (security, sharing, previous versions, ...) are one button away.
//!
//! Nothing here reads file contents unasked: sizes, times and attributes come from listings and
//! `GetCompressedFileSize`, so a cloud file that is not on this device is never downloaded. The
//! only reads are the picture of an image or video (never of a cloud file) and a checksum the
//! user asks for.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use arke_core::Entry;
use arke_core::dirsize::{Category, Space};
use arke_core::exif::PhotoInfo;
use arke_core::filetype::{FileKind, file_kind};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement, KeyBinding,
    ObjectFit, Render, RenderImage, Subscription, Window, WindowControlArea, actions, div, img,
    prelude::*, px, svg,
};
use rust_i18n::t;

use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::{Services, caption_buttons, kind_icon, spawn_thread};
use crate::settings::SettingsStore;
use crate::shell::{FileDetails, FileOp, Place};
use crate::text_input::{InputEvent, TextInput};
use crate::theme::{self, UiFont as _};

mod cards;
mod commands;
mod count;
mod facts;
mod hash;
mod read;
mod window;

use cards::button;
use count::{Fast, coalesce, count_space, service_profiles, table_reader};
use read::read_items;
use window::window_title;

pub(crate) use read::on_disk_of;
pub(crate) use window::open;
#[cfg(test)]
pub(crate) use window::{Saved, place_window, start_bounds};

actions!(properties, [CloseProperties]);

const CONTEXT: &str = "Properties";

/// From this width on the cards sit in two columns, below it in one.
const TWO_COLUMNS_FROM: f32 = 680.;

/// One of the sizes above at the interface scale.
fn sc(base: f32) -> f32 {
    f32::from(theme::scaled_px(base))
}
/// Picture or icon of the item at the top.
const HERO: gpui::Pixels = px(96.);
/// Estimated heights, to size the window to its content.
const EST_TITLE: f32 = 44.;
const EST_FOOTER: f32 = 56.;
const EST_NAME: f32 = 40.;
const EST_LINE: f32 = 20.;
const HERO_H: f32 = 96.;
const EST_ACTIONS: f32 = 44.;
const EST_HEADING: f32 = 34.;
const EST_GAP: f32 = 14.;

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseProperties, Some(CONTEXT)),
        KeyBinding::new("ctrl-w", CloseProperties, Some(CONTEXT)),
    ]);
}

/// The item a window shows.
#[derive(Clone, Debug)]
struct Row {
    path: PathBuf,
    entry: Entry,
}

/// A drive's capacity and file system.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Drive {
    label: String,
    file_system: String,
    free: u64,
    total: u64,
}

/// What a photo says about itself.
struct PhotoMeta {
    width: u32,
    height: u32,
    info: Option<PhotoInfo>,
}

/// What the first read of the items brings.
struct Loaded {
    rows: Vec<Row>,
    unreadable: usize,
    details: FileDetails,
    target: Option<PathBuf>,
    app: Option<String>,
    drive: Option<Drive>,
    cluster: u64,
    icon: Option<Arc<RenderImage>>,
    /// The picture is of the content (a photo, a frame of a video), not an icon.
    picture: bool,
    photo: Option<PhotoMeta>,
    /// The file came from the internet (`Zone.Identifier`).
    blocked: bool,
    places: Vec<Place>,
}

/// Where counting a folder stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Counting {
    Running,
    Done,
    Stopped,
}

/// A check box that can also say "some".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tri {
    Off,
    Mixed,
    On,
}

/// A checksum, asked for with a click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HashState {
    Idle,
    /// Percent read so far.
    Running(u8),
    Done(String),
    Failed(String),
}

/// What background work reports back.
enum Msg {
    Loaded(Box<Loaded>),
    Space(Space, Counting),
    Attribute {
        /// The attributes the items had before, to put back when it failed.
        before: Vec<u32>,
        result: Result<(), String>,
    },
    Renamed {
        op: FileOp,
        to: PathBuf,
        result: Result<Option<crate::shell::Undo>, String>,
    },
    App(Result<Option<String>, String>),
    Native(Result<(), String>),
    Hash(HashState),
    Unblocked(Result<(), String>),
    /// Reading this drive's file table took this long (ms): remembered for the next count.
    TableTime(String, crate::settings::TableTime),
    /// An action from the quick row that failed.
    Action(Result<(), String>),
}

pub(crate) struct Properties {
    services: Services,
    /// The search index, which answers a folder's space at once when it follows its drive live
    /// (`IndexService::usage_below`); otherwise the folder is walked.
    index: Option<Arc<arke_core::index_service::IndexService>>,
    /// How long reading each drive's file table took before (`Settings::mft_list`).
    table_times: std::collections::BTreeMap<String, crate::settings::TableTime>,
    focus: FocusHandle,
    /// The items asked about, with whether each is a folder.
    targets: Vec<(PathBuf, bool)>,
    loaded: Option<Loaded>,
    name_input: Entity<TextInput>,
    /// The name as it is on disk (what the box goes back to on Esc).
    name: String,
    space: Option<Space>,
    counting: Counting,
    cancel: Arc<AtomicBool>,
    hash: HashState,
    hash_cancel: Arc<AtomicBool>,
    /// Attribute changes on a folder reach what is inside too.
    recursive: bool,
    tx: flume::Sender<Msg>,
    name_error: Option<String>,
    attr_error: Option<String>,
    app_error: Option<String>,
    native_error: Option<String>,
    action_error: Option<String>,
    unblock_error: Option<String>,
    /// The height the window last sized itself to, when and whether the user took over.
    fit_height: f32,
    fit_at: Instant,
    user_sized: bool,
    /// Height of what is drawn, as worked out while drawing.
    estimate: Cell<f32>,
    /// How many columns the cards were last laid out in.
    columns: Cell<u8>,
    _subscriptions: Vec<Subscription>,
}

impl Drop for Properties {
    fn drop(&mut self) {
        // A folder still being counted, or a checksum under way, stops with the window.
        self.cancel.store(true, Ordering::Relaxed);
        self.hash_cancel.store(true, Ordering::Relaxed);
    }
}

fn leaf(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// `C:\` for `C:\a\b`; `None` for paths without a drive (servers, relative paths).
fn root_of(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut root = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => root.push(part),
            _ => break,
        }
    }
    (root.parent().is_none() && root.as_os_str().len() >= 2).then_some(root)
}

fn is_drive_root(path: &Path) -> bool {
    path.parent().is_none() && root_of(path).is_some_and(|r| r == path)
}

fn count_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

impl Properties {
    pub(crate) fn new(
        services: Services,
        targets: Vec<(PathBuf, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Light or dark, the accent and the material, as the main window has them.
        crate::workspace::apply_theme(window, cx);
        let (tx, rx) = flume::unbounded::<Msg>();
        let name = match targets.as_slice() {
            [(path, _)] => leaf(path),
            _ => String::new(),
        };
        let name_input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_text(name.clone(), cx);
            input
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let input_focus = name_input.read(cx).focus_handle(cx);
        let user_sized = SettingsStore::global(cx)
            .read(cx)
            .settings
            .properties_window
            .is_some_and(|p| p.height.is_some());
        let mut subscriptions = vec![
            cx.subscribe_in(
                &name_input,
                window,
                |this, _, event: &InputEvent, _window, cx| match event {
                    InputEvent::Confirm => this.commit_name(cx),
                    InputEvent::Cancel => this.revert_name(cx),
                    InputEvent::Changed => {
                        if this.name_error.take().is_some() {
                            cx.notify();
                        }
                    }
                },
            ),
            // Clicking elsewhere applies the name, like pressing Enter.
            cx.on_blur(&input_focus, window, |this, _, cx| this.commit_name(cx)),
            cx.observe_window_appearance(window, |_, window, cx| {
                crate::workspace::apply_theme(window, cx);
                window.refresh();
            }),
            cx.observe_window_bounds(window, |this, window, cx| this.bounds_changed(window, cx)),
        ];
        // Whether the folder is a favorite (its action's label), and the size units.
        subscriptions.extend(crate::redraw::follow(crate::redraw::Stores::SETTINGS, cx));
        let this = Self {
            services,
            index: crate::global_search::GlobalSearch::local_service(cx),
            table_times: crate::settings::SettingsStore::global(cx)
                .read(cx)
                .settings
                .mft_list
                .clone(),
            focus,
            targets,
            loaded: None,
            name_input,
            name,
            space: None,
            counting: Counting::Running,
            cancel: Arc::new(AtomicBool::new(false)),
            hash: HashState::Idle,
            hash_cancel: Arc::new(AtomicBool::new(false)),
            recursive: false,
            tx,
            name_error: None,
            attr_error: None,
            app_error: None,
            native_error: None,
            action_error: None,
            unblock_error: None,
            fit_height: 0.,
            fit_at: Instant::now(),
            user_sized,
            estimate: Cell::new(0.),
            columns: Cell::new(0),
            _subscriptions: subscriptions,
        };
        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv_async().await {
                // Whatever piled up while the window was busy (or the machine was) is handled
                // as one: a count's snapshot makes the ones before it worthless.
                let mut batch = vec![first];
                batch.extend(rx.try_iter());
                for msg in coalesce(batch) {
                    if this.update(cx, |this, cx| this.handle(msg, cx)).is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
        this.start_loading();
        this
    }

    // ───────────────────────────── Reading ─────────────────────────────

    fn start_loading(&self) {
        let services = self.services.clone();
        let index = self.index.clone();
        let table_times = self.table_times.clone();
        let targets = self.targets.clone();
        let tx = self.tx.clone();
        let cancel = Arc::clone(&self.cancel);
        // The count needs the rows, the details and the cluster size, nothing else: it starts the
        // moment `read_items` has them, on its own thread, not after the picture, the program and
        // the places (shell calls that can take seconds on a slow drive or a busy virus scanner).
        let (ready_tx, ready_rx) = flume::bounded::<(Vec<Row>, FileDetails, u64)>(1);
        let (count_services, count_tx) = (services.clone(), tx.clone());
        spawn_thread("properties-count", move || {
            let Ok((rows, details, cluster)) = ready_rx.recv() else {
                return;
            };
            let table = table_reader();
            let profiles = service_profiles();
            // Shared by the folders of this window: what one teaches is used for the next.
            let table_times = parking_lot::Mutex::new(table_times);
            let fast = Fast {
                index: index.as_deref(),
                table: table.as_deref(),
                table_times: &table_times,
                profiles: profiles.as_ref(),
                seeks: crate::platform::sys::drive_seeks,
            };
            count_space(
                &count_services,
                &fast,
                &rows,
                details,
                cluster,
                &cancel,
                &count_tx,
            );
        });
        spawn_thread("properties-load", move || {
            let loaded = read_items(&services, &targets, &mut |rows, details, cluster| {
                let _ = ready_tx.send((rows.to_vec(), details, cluster));
            });
            let _ = tx.send(Msg::Loaded(Box::new(loaded)));
        });
    }

    fn handle(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Loaded(loaded) => {
                self.loaded = Some(*loaded);
            }
            Msg::TableTime(volume, time) => {
                use crate::settings::TableTime;
                TableTime::learn(&mut self.table_times, volume.clone(), time);
                crate::settings::SettingsStore::global(cx).update(cx, |store, cx| {
                    store.update(|s| TableTime::learn(&mut s.mft_list, volume, time), cx);
                });
            }
            Msg::Space(space, counting) => {
                // Stopped by the user: what comes in late is dropped.
                if self.counting == Counting::Stopped {
                    return;
                }
                self.space = Some(space);
                self.counting = counting;
            }
            Msg::Attribute { before, result } => match result {
                Ok(()) => self.attr_error = None,
                Err(error) => {
                    // Put the check box back: what is shown is what is on disk.
                    if let Some(loaded) = self.loaded.as_mut() {
                        for (row, old) in loaded.rows.iter_mut().zip(before) {
                            row.entry.attributes = old;
                        }
                    }
                    self.attr_error = Some(t!("props.attr_failed", error = error).into_owned());
                }
            },
            Msg::Renamed { op, to, result } => match result {
                Ok(undo) => {
                    self.name_error = None;
                    if let FileOp::Rename { new_name, .. } = &op {
                        self.renamed(to, new_name);
                    }
                    if let Some(undo) = undo {
                        let redo = crate::shell::redo_of(&op, &undo);
                        crate::explorer::UndoHistory::push(cx, op.verb(), undo, redo, true);
                    }
                }
                Err(error) => {
                    self.name_error = Some(t!("props.rename_failed", error = error).into_owned());
                }
            },
            Msg::App(result) => match result {
                Ok(app) => {
                    self.app_error = None;
                    if let Some(loaded) = self.loaded.as_mut() {
                        loaded.app = app;
                    }
                }
                Err(error) => self.app_error = Some(error),
            },
            Msg::Native(result) => self.native_error = result.err(),
            Msg::Hash(state) => {
                // Cancelled meanwhile: what arrives late is dropped.
                if matches!(self.hash, HashState::Running(_)) {
                    self.hash = state;
                }
            }
            Msg::Unblocked(result) => match result {
                Ok(()) => {
                    self.unblock_error = None;
                    if let Some(loaded) = self.loaded.as_mut() {
                        loaded.blocked = false;
                    }
                }
                Err(error) => self.unblock_error = Some(error),
            },
            Msg::Action(result) => self.action_error = result.err(),
        }
        cx.notify();
    }

    /// The single item now lives at `to`.
    fn renamed(&mut self, to: PathBuf, new_name: &str) {
        new_name.clone_into(&mut self.name);
        if let Some(target) = self.targets.first_mut() {
            target.0.clone_from(&to);
        }
        if let Some(row) = self.loaded.as_mut().and_then(|l| l.rows.first_mut()) {
            row.path = to;
            row.entry.name = Arc::from(new_name);
            row.entry.sort_key = Arc::from(new_name.to_lowercase());
        }
    }

    #[cfg(test)]
    pub(crate) const fn hash_for_test(&self) -> &HashState {
        &self.hash
    }

    #[cfg(test)]
    pub(crate) const fn is_counting_for_test(&self) -> bool {
        matches!(self.counting, Counting::Running)
    }

    #[cfg(test)]
    pub(crate) const fn is_stopped_for_test(&self) -> bool {
        matches!(self.counting, Counting::Stopped)
    }

    #[cfg(test)]
    pub(crate) const fn is_loaded_for_test(&self) -> bool {
        self.loaded.is_some()
    }

    #[cfg(test)]
    pub(crate) fn errors_for_test(&self) -> [Option<&str>; 6] {
        [
            self.name_error.as_deref(),
            self.attr_error.as_deref(),
            self.app_error.as_deref(),
            self.native_error.as_deref(),
            self.action_error.as_deref(),
            self.unblock_error.as_deref(),
        ]
    }

    #[cfg(test)]
    pub(crate) fn app_for_test(&self) -> Option<String> {
        self.loaded.as_ref().and_then(|l| l.app.clone())
    }

    #[cfg(test)]
    pub(crate) fn target_for_test(&self) -> Option<PathBuf> {
        self.loaded.as_ref().and_then(|l| l.target.clone())
    }

    #[cfg(test)]
    pub(crate) fn blocked_for_test(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.blocked)
    }

    #[cfg(test)]
    pub(crate) fn picture_for_test(&self) -> (bool, bool) {
        self.loaded
            .as_ref()
            .map_or((false, false), |l| (l.icon.is_some(), l.picture))
    }

    #[cfg(test)]
    pub(crate) fn drive_for_test(&self) -> Option<(String, String, u64, u64)> {
        self.loaded
            .as_ref()
            .and_then(|l| l.drive.clone())
            .map(|d| (d.label, d.file_system, d.free, d.total))
    }

    #[cfg(test)]
    pub(crate) fn name_input_for_test(&self) -> Entity<TextInput> {
        self.name_input.clone()
    }

    #[cfg(test)]
    pub(crate) fn cancel_for_test(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    #[cfg(test)]
    pub(crate) fn path_for_test(&self) -> Option<PathBuf> {
        self.targets.first().map(|t| t.0.clone())
    }

    #[cfg(test)]
    pub(crate) const fn columns_for_test(&self) -> u8 {
        self.columns.get()
    }

    #[cfg(test)]
    pub(crate) const fn height_for_test(&self) -> (f32, bool) {
        (self.fit_height, self.user_sized)
    }
}

/// What the "where the space goes" card draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpaceView {
    pub(crate) total: u64,
    pub(crate) categories: Vec<(Category, u64)>,
    /// Name and size of the biggest folders inside, biggest first.
    pub(crate) largest: Vec<(String, u64)>,
}

/// One line of the General or Time card.
struct InfoRow {
    id: &'static str,
    label: String,
    value: String,
    /// Clicking the value shows this in Arke.
    link: Option<PathBuf>,
    /// A "Stop" link follows while it is still being counted.
    stoppable: bool,
    /// Belongs in the Time card.
    time: bool,
}

impl InfoRow {
    fn plain(id: &'static str, label: impl std::fmt::Display, value: String) -> Self {
        Self {
            id,
            label: label.to_string(),
            value,
            link: None,
            stoppable: false,
            time: false,
        }
    }

    fn time(id: &'static str, label: impl std::fmt::Display, value: String) -> Self {
        Self {
            time: true,
            ..Self::plain(id, label, value)
        }
    }

    fn link(
        id: &'static str,
        label: impl std::fmt::Display,
        value: String,
        link: Option<PathBuf>,
    ) -> Self {
        Self {
            link,
            ..Self::plain(id, label, value)
        }
    }
}

// ───────────────────────────── Drawing ─────────────────────────────

impl Focusable for Properties {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A small action under the name: icon and label.
fn action(
    id: &'static str,
    icon: Icon,
    label: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    crate::components::Button::new(id, label.to_string())
        .icon(icon)
        .in_row()
        .on_click(on_click)
        .into_any_element()
}

impl Properties {
    /// The picture or icon, the name, what is worth knowing about the item and the quick actions.
    #[expect(
        clippy::too_many_lines,
        reason = "one layout: picture, name and summary"
    )]
    fn hero(&self, cx: &mut Context<Self>) -> (AnyElement, f32) {
        let loaded = self.loaded.as_ref();
        let single = self.single();
        let drive = self.is_drive();
        let picture = loaded.is_some_and(|l| l.picture);
        let inner: AnyElement = match (loaded.and_then(|l| l.icon.clone()), single) {
            (Some(image), _) if picture => img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            (Some(image), _) => img(image).size(px(56.)).into_any_element(),
            (None, Some(_)) if drive => svg()
                .path(Icon::Drive.path())
                .size(px(56.))
                .text_color(theme::text_muted())
                .into_any_element(),
            (None, Some(row)) => kind_icon(file_kind(&row.entry), px(60.)),
            (None, None) => kind_icon(
                if !self.rows().is_empty() && self.rows().iter().all(|r| r.entry.is_dir_like()) {
                    FileKind::Folder
                } else {
                    FileKind::Other
                },
                px(60.),
            ),
        };
        let thumb = div()
            .id("props-hero")
            .debug_selector(|| "props-hero".to_owned())
            .size(HERO)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(theme::r_12())
            .bg(theme::card())
            .border_1()
            .border_color(theme::line())
            .when(picture, |d| d.shadow(theme::elev_1()))
            .child(inner);
        let editable = single.is_some_and(|r| !is_drive_root(&r.path));
        let title: AnyElement = if editable {
            div()
                .id("props-name")
                .debug_selector(|| "props-name".to_owned())
                .w_full()
                .min_w_0()
                .h(theme::h_ctl())
                .px(theme::s_8())
                .flex()
                .items_center()
                .rounded(theme::r_8())
                .bg(theme::surface())
                .border_1()
                .border_color(if self.name_error.is_some() {
                    theme::danger()
                } else {
                    theme::line_strong()
                })
                .text_size(theme::fs_15())
                // The field is named "Name" for screen readers (`text_input.rs`).
                .when(crate::a11y::active(), |d| {
                    d.child(crate::a11y::label_scope(t!("col.name").into_owned().into()))
                })
                .child(self.name_input.clone())
                .when(crate::a11y::active(), |d| {
                    d.child(crate::a11y::end_label_scope())
                })
                .into_any_element()
        } else {
            let text = match (single, loaded.and_then(|l| l.drive.as_ref())) {
                (_, Some(d)) if !d.label.is_empty() => format!("{} ({})", d.label, self.name),
                (Some(_), _) => self.name.clone(),
                _ => tn!("props.items", self.targets.len()).into_owned(),
            };
            div()
                .w_full()
                .min_w_0()
                .text_size(theme::fs_20())
                .font_weight(theme::FW_STRONG)
                .text_color(theme::text())
                .truncate()
                .child(text)
                .into_any_element()
        };
        let lines = self.summary();
        let actions = self.actions(cx);
        let height = (EST_NAME
            + lines.len() as f32 * EST_LINE
            + actions.as_ref().map_or(0., |(_, h)| h + 8.))
        .max(HERO_H);
        let element = div()
            .flex()
            .items_start()
            .gap(theme::s_16())
            .child(thumb)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::s_6())
                    .child(title)
                    .when_some(self.name_error.as_ref(), |d, e| {
                        d.child(
                            div()
                                .id("props-name-error")
                                .debug_selector(|| "props-name-error".to_owned())
                                .a11y_live(gpui::Role::Alert, e.clone())
                                .text_size(theme::fs_12())
                                .text_color(theme::danger())
                                .child(e.clone()),
                        )
                    })
                    .children(lines.into_iter().map(|line| {
                        div()
                            .text_size(theme::fs_13())
                            .text_color(theme::text_muted())
                            .child(line)
                    }))
                    .children(actions.map(|(a, _)| div().pt(theme::s_4()).child(a))),
            )
            .into_any_element();
        (element, height)
    }

    /// Open, Copy path, ... for what is shown.
    fn actions(&self, cx: &mut Context<Self>) -> Option<(AnyElement, f32)> {
        self.loaded.as_ref()?;
        let single = self.single();
        let mut row = div().flex().flex_wrap().gap(theme::s_8());
        if let Some(item) = single {
            row = row.child(action(
                "props-act-open",
                Icon::Open,
                t!("props.act_open"),
                cx.listener(|this, _: &ClickEvent, _, cx| this.open_item(cx)),
            ));
            if item.entry.is_dir_like() && !self.is_drive() {
                row = row.child(action(
                    "props-act-tab",
                    Icon::TabOpen,
                    t!("menu.open_in_new_tab"),
                    cx.listener(|this, _: &ClickEvent, _, cx| this.open_in_new_tab(cx)),
                ));
            } else if !item.entry.is_dir_like() {
                row = row.child(action(
                    "props-act-with",
                    Icon::OpenWith,
                    t!("props.act_open_with"),
                    cx.listener(|this, _: &ClickEvent, window, _| this.change_app(window)),
                ));
            }
        }
        row = row.child(action(
            "props-act-copy",
            Icon::CopyPath,
            t!("menu.copy_path"),
            cx.listener(|this, _: &ClickEvent, _, _| this.copy_path()),
        ));
        if let Some(item) = single {
            if item.entry.is_dir_like() && !self.is_drive() {
                let pinned = self.is_favorite(cx);
                row = row.child(action(
                    "props-act-fav",
                    Icon::Pin,
                    if pinned {
                        t!("props.act_unfavorite")
                    } else {
                        t!("props.act_favorite")
                    },
                    cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_favorite(cx)),
                ));
            } else if !item.entry.is_dir_like() {
                let path = item.path.clone();
                row = row.child(action(
                    "props-act-show",
                    Icon::External,
                    t!("props.act_show"),
                    cx.listener(move |_, _: &ClickEvent, _, cx| Self::reveal(&path, cx)),
                ));
            }
        }
        let error = self.action_error.as_ref().map(|e| {
            div()
                .id("props-action-error")
                .debug_selector(|| "props-action-error".to_owned())
                .text_size(theme::fs_12())
                .text_color(theme::danger())
                .child(e.clone())
        });
        let height = EST_ACTIONS + if error.is_some() { 20. } else { 0. };
        Some((
            div()
                .flex()
                .flex_col()
                .gap(theme::s_6())
                .child(row)
                .children(error)
                .into_any_element(),
            height,
        ))
    }

    fn title_bar(&self, window: &Window) -> AnyElement {
        let title = window_title(&self.targets);
        div()
            .flex_none()
            .h(px(EST_TITLE))
            .flex()
            .items_center()
            .child(
                div()
                    .id("props-titlebar")
                    .window_control_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full()
                    .px(theme::s_16())
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        svg()
                            .path(Icon::Info.path())
                            .size(theme::icon())
                            .flex_none()
                            .text_color(theme::text_muted()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::fs_13())
                            .text_color(theme::text_muted())
                            .child(title),
                    ),
            )
            .child(div().pr(theme::s_8()).child(caption_buttons(window)))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_none()
            .px(theme::s_16())
            .py(theme::s_12())
            .flex()
            .flex_col()
            .gap(theme::s_6())
            .when_some(self.native_error.as_ref(), |d, e| {
                d.child(
                    div()
                        .id("props-native-error")
                        .debug_selector(|| "props-native-error".to_owned())
                        .text_size(theme::fs_12())
                        .text_color(theme::danger())
                        .child(e.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(button(
                        "props-native",
                        t!("props.windows_properties"),
                        cx.listener(|this, _: &ClickEvent, window, _| {
                            this.windows_properties(window);
                        }),
                    ))
                    .child(button(
                        "props-close",
                        t!("props.close"),
                        cx.listener(|this, _: &ClickEvent, window, _| this.close_window(window)),
                    )),
            )
            .into_any_element()
    }
}

impl Render for Properties {
    #[expect(
        clippy::too_many_lines,
        reason = "one layout: hero, the two columns of cards, footer"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::redraw::drawing(cx.entity_id());
        let columns = f32::from(window.bounds().size.width) >= sc(TWO_COLUMNS_FROM);
        self.columns.set(if columns { 2 } else { 1 });
        let mut estimate = EST_TITLE + EST_FOOTER + 8. + 32.;
        let body = if self.loaded.is_some() {
            let (hero, hero_h) = self.hero(cx);
            estimate += hero_h + EST_GAP;
            let mut left: Vec<(AnyElement, f32)> = vec![self.general_card(cx)];
            let mut right: Vec<(AnyElement, f32)> = Vec::new();
            right.extend(self.time_card());
            // A drive has no attributes to set here.
            let security = (!self.is_drive()).then(|| self.security_card(cx));
            let space = self.space_card();
            if columns && space.is_none() {
                // No space card: the attributes go under the times, so the two sides stay level.
                right.extend(security);
            } else {
                left.extend(security);
                right.extend(space);
            }
            let stack = |cards: Vec<(AnyElement, f32)>| {
                let height = cards.iter().map(|(_, h)| h).sum::<f32>();
                let element = div()
                    .flex()
                    .flex_col()
                    .gap(theme::s_12())
                    .children(cards.into_iter().map(|(c, _)| c));
                (element, height)
            };
            let (left, left_h) = stack(left);
            let (right, right_h) = stack(right);
            let grid = if columns {
                estimate += left_h.max(right_h);
                div()
                    .flex()
                    .items_start()
                    .gap(theme::s_16())
                    .child(
                        left.id("props-col-left")
                            .debug_selector(|| "props-col-left".to_owned())
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(right_h > 0., |d| {
                        d.child(
                            right
                                .id("props-col-right")
                                .debug_selector(|| "props-col-right".to_owned())
                                .flex_1()
                                .min_w_0(),
                        )
                    })
            } else {
                estimate += left_h + right_h + if right_h > 0. { EST_GAP } else { 0. };
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::s_12())
                    .child(
                        left.id("props-col-left")
                            .debug_selector(|| "props-col-left".to_owned()),
                    )
                    .when(right_h > 0., |d| d.child(right))
            };
            div()
                .flex()
                .flex_col()
                .gap(theme::s_12())
                .child(hero)
                .child(grid)
                .into_any_element()
        } else {
            estimate += 120.;
            div()
                .text_size(theme::fs_13())
                .text_color(theme::text_muted())
                .child(t!("props.calculating").to_string())
                .into_any_element()
        };
        // Worked out in sizes at 100%.
        self.estimate.set(sc(estimate));
        self.fit_window(window, cx);
        div()
            .id("properties")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::frame())
            .ui_font()
            .text_size(theme::fs_13())
            .text_color(theme::text())
            .child(self.title_bar(window))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(theme::s_8())
                    .rounded(theme::r_12())
                    .bg(theme::paper())
                    .overflow_hidden()
                    .child(
                        div()
                            .id("props-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .p(theme::s_16())
                            .child(body),
                    ),
            )
            .child(self.footer(cx))
    }
}
