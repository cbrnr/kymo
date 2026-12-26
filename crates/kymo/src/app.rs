//! The window: no recording, one being opened, one on screen, or why it couldn't open.

use std::collections::VecDeque;
use std::fs::File;
use std::future::Future;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use anyhow::Result;
use eframe::egui::{self, Event, Ui};
use kymo_core::annotation_file::{self, Format};
use kymo_core::channel_file;
use kymo_core::pyramid::{Sidecar, SidecarError};
use kymo_core::service::{PyramidStore, ServiceOptions, TileService};
use kymo_core::stim::EventOptions;

use crate::action::Action;
use crate::annotations::AnnotationColors;
use crate::app_mode::AppMode;
use crate::disk_cache::DiskCache;
use crate::display::{Calibrations, Density, Monitor, connected_edids, density, match_edid};
use crate::document::{self, Document, Loading, error_text, file_name, format_duration, plural};
use crate::keymap::{Keymap, Platform};
use crate::native_menu::NativeMenu;
use crate::opened::Inbox;
use crate::playback::Speed;
use crate::recent::Recent;
use crate::save::write_file;
use crate::settings::{
    Settings, Theme, load_annotation_colors, load_calibrations, save_annotation_colors,
    save_calibrations,
};
use crate::ui::Overlay;
use crate::ui::calibrate::{Screen, calibrate_window};
use crate::ui::filters::{self as filters_ui, filters_window};
use crate::ui::focus::Windows;
use crate::ui::fonts::apply_fonts;
use crate::ui::go_to::{GoToField, go_to_window};
use crate::ui::gpu::Gpu;
use crate::ui::info::info_window;
use crate::ui::menus::{MenuState, about_window, egui_menu_bar, shortcuts_window};
use crate::ui::push_button::PushButton;
use crate::ui::settings::{CalibrateRow, DiskCacheRow, settings_window};
use crate::ui::start::{Picked, StartScreen};
use crate::ui::theme;
use crate::ui::title_bar::{self, TitleBar};
use crate::ui::toolbar::{self, MenuButton};
use crate::ui::types::channel_types_window;
use crate::update::{self, Check, Release, Source, UpdateState};
use crate::viewer::{TopBar, Viewer};
use crate::window_chrome::Chrome;

const APP_NAME: &str = "Kymo";

/// What the monitor the window is on was looked up for: the monitor's size in points and
/// the system's scale, and on macOS, where the window's screen is asked for, where the
/// window is.
type MonitorQuery = (Option<egui::Vec2>, Option<f32>, Option<egui::Pos2>);

/// The smallest the window gets, in points.
const MIN_WINDOW_SIZE: [f32; 2] = [640.0, 480.0];

/// The title of the notice that a check for updates failed.
const UPDATE_FAILED: &str = "Could Not Check for Updates";

/// The app's icon, for the window: the title bar and taskbar's on Windows and X11. Wayland
/// takes it from the desktop entry instead; macOS gets [`window_icon`]'s.
pub fn icon() -> egui::IconData {
    // Embedded, so it can only fail if the file in the repository is broken, which a test checks.
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/png/kymo-256.png"))
        .expect("the embedded icon is a valid PNG")
}

/// The icon eframe gives the window, and on macOS the Dock while Kymo runs. In an app bundle
/// that is none: the bundle's own icon adapts to light, dark, tinted and clear mode, which
/// any image set at runtime (eframe would set egui's logo without one) would replace. eframe
/// leaves the Dock alone when the image is invalid, as this one is. A bare binary has no
/// bundle icon and gets one drawn on macOS's icon grid, with its margins, as the Dock expects.
#[cfg(target_os = "macos")]
fn window_icon() -> egui::IconData {
    let bundled = objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some();
    if bundled {
        return egui::IconData {
            rgba: Vec::new(),
            width: 1,
            height: 1,
        };
    }
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/png/kymo-macos-256.png"))
        .expect("the embedded icon is a valid PNG")
}

#[cfg(not(target_os = "macos"))]
fn window_icon() -> egui::IconData {
    icon()
}

/// How the window keeps recordings and shows its menus, and the settings it starts with.
#[derive(Clone, Debug)]
pub struct Options {
    /// Where pyramid sidecars go; `None` keeps pyramids in memory.
    pub sidecar_dir: Option<PathBuf>,
    pub menus: Menus,
    pub settings: Settings,
    /// Colors picked for annotation descriptions, as remembered from earlier runs.
    pub annotation_colors: AnnotationColors,
    /// The recordings opened last, for File → Open Recent, as remembered from earlier runs.
    pub recent: Recent,
    /// Where Check for Updates asks; `None` checks nowhere (and says so when asked).
    pub updates: Option<Source>,
    /// When the startup check last ran and the version skipped, from earlier runs.
    pub update_state: UpdateState,
    /// The widths of the monitors calibrated, as remembered from earlier runs.
    pub calibrations: Calibrations,
    /// Whether a monitor's size is read from its EDID (Linux); off in tests, which mustn't
    /// depend on the machine's monitors.
    pub edids: bool,
    /// Whether text is in the system's interface font where Kymo has one (macOS, Windows;
    /// see [`crate::ui::fonts`]), as egui's, Ubuntu Light, is thin and looks foreign there;
    /// off for egui's fonts, which lay text out the same on every platform.
    pub system_font: bool,
}

/// Where the menu bar comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menus {
    /// The system's, handed over with [`KymoApp::set_native_menu`] (macOS, Windows).
    Native,
    /// Drawn by egui in the window, as on `Platform` (Linux).
    Egui(Platform),
}

impl Default for Options {
    /// Sidecars in the user's cache directory; native menus where the platform has them;
    /// default settings, no annotation colors picked, no recent recordings; no update
    /// checks (`run` asks GitHub); the system's font.
    fn default() -> Self {
        let platform = Platform::current();
        Options {
            sidecar_dir: Sidecar::default_dir(),
            menus: if platform.native_menu() {
                Menus::Native
            } else {
                Menus::Egui(platform)
            },
            settings: Settings::default(),
            annotation_colors: AnnotationColors::new(),
            calibrations: Calibrations::new(),
            edids: true,
            recent: Recent::default(),
            updates: None,
            update_state: UpdateState::default(),
            system_font: true,
        }
    }
}

pub struct KymoApp {
    state: State,
    gpu: Gpu,
    keymap: Keymap,
    options: Options,
    native_menu: Option<NativeMenu>,
    /// The window's title bar, unified with the header bar egui draws (macOS).
    chrome: Option<Chrome>,
    /// The monitor the window is on, and what it was looked up for (see
    /// [`monitor_density`](Self::monitor_density)).
    monitor: Option<(MonitorQuery, Option<Monitor>)>,
    /// Where the toolbar's menu button was last drawn, for the system's menu to open below
    /// it (Windows).
    menu_button: Option<egui::Rect>,
    show_sidebar: bool,
    /// How stim codes are annotated, for this recording and the ones opened after it.
    stim_options: EventOptions,
    shortcuts_open: bool,
    about_open: bool,
    settings_open: bool,
    /// The disk cache Settings shows.
    disk_cache: DiskCache,
    /// The open recording's sidecars and the limit the disk cache was last trimmed for (see
    /// [`KymoApp::trim_disk_cache`]); `None` before the first trim.
    trimmed: Option<(Vec<PathBuf>, u64)>,
    /// Whether the Recording Info window is open.
    info_open: bool,
    /// Whether the Channel Types window is open, and what its filter holds.
    channel_types_open: bool,
    channel_types_filter: String,
    /// Whether the open recording's channels are filtered with their types' cutoffs.
    filters_on: bool,
    filters_open: bool,
    filter_fields: filters_ui::Fields,
    /// Whether the Calibrate Screen window is open.
    calibrate_open: bool,
    /// Go to Time…, and what its field holds.
    go_to_open: bool,
    go_to: GoToField,
    /// The window that has the keyboard, and the focus each window had.
    windows: Windows,
    /// The window without a recording.
    start: StartScreen,
    /// The window title last set.
    title: String,
    /// Answers to the next file dialogs, in order, instead of the system's (`None` cancels),
    /// for tests.
    dialog_answers: Option<VecDeque<Option<PathBuf>>>,
    /// The file dialog asked for or on screen.
    file_dialog: Option<FileDialog>,
    /// What waits for the answer to "Save the changes?".
    leaving: Option<Leave>,
    /// A message in a window: its title and text.
    notice: Option<(String, String)>,
    /// Whether the user was told that the disk cache can't be used, once per run.
    told_no_cache: bool,
    /// The check for updates under way, and whether it was asked for from the menu (which
    /// reports every answer).
    update_check: Option<(Check, bool)>,
    /// A newer release, offered in a window until it is answered.
    update_offer: Option<Release>,
    /// The window may close: its unsaved changes were saved or given up.
    closing: bool,
    /// The system's app mode where winit can't tell it (Windows, Linux), which System
    /// follows where it is known (see [`AppMode`]).
    app_mode: AppMode,
    /// The theme setting, the system's theme and the app mode it was last applied for.
    theme_applied: Option<(Theme, Option<egui::Theme>, Option<bool>)>,
    /// The accent color the looks were last made with (see [`theme::apply`]); `None` as
    /// the app starts, so the first frame makes them.
    accent_applied: Option<Option<egui::Color32>>,
    /// Whether the window had focus in the last frame: gaining it reads the accent color
    /// again (see [`AppMode::refresh_accent`]).
    focused: bool,
    /// Files the system hands over (Finder on macOS), once [`receive_opened`](Self::receive_opened)
    /// connects it.
    opened: Option<Arc<Inbox>>,
}

/// What the unsaved changes question holds up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leave {
    Close,
    /// Open a recording picked in the file dialog.
    Open,
    /// Open this recording (dropped on the window).
    OpenPath(PathBuf),
    Quit,
}

/// A file dialog, and what its answer is for.
enum Dialog {
    Open,
    /// Where to save the annotations, suggesting a path; then what the unsaved changes
    /// question held up, if the save succeeded.
    Save(PathBuf, Option<Leave>),
    /// Where to export the shown annotations, suggesting a path.
    Export(PathBuf),
    Load,
    /// Where to save the channels, suggesting a path.
    SaveChannels(PathBuf),
    /// Which `channels.tsv` to load, suggesting a path.
    LoadChannels(PathBuf),
}

/// A recording ready to show, as the loading thread hands it over.
type Opened = (Document, TileService);

enum State {
    Empty,
    Loading(Loading<Opened>),
    Ready(Box<Viewer>),
    Failed { path: PathBuf, error: String },
}

impl KymoApp {
    /// A window opening `path`, or showing a file dialog without one.
    pub fn new(ctx: &egui::Context, gpu: Gpu, options: Options, path: Option<PathBuf>) -> Self {
        // ⌘+ and ⌘− zoom time, not the interface. The title bar's theme is ours: egui sets
        // it only when its theme changes, not again when the system's does (see
        // `apply_theme`). A press held any time still clicks when released over the widget,
        // as native buttons do; egui gives up on it after 0.8 s otherwise, and the widget
        // loses its hover and pressed looks while held.
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            o.sync_window_theme = false;
            o.input_options.max_click_duration = f64::INFINITY;
        });
        apply_fonts(ctx, options.system_font);
        gpu.set_budget(options.settings.gpu_memory_bytes());
        let disk_cache = DiskCache::new(options.sidecar_dir.clone());
        let mut app = KymoApp {
            state: State::Empty,
            gpu,
            keymap: Keymap::new(Platform::current()),
            options,
            native_menu: None,
            menu_button: None,
            chrome: None,
            monitor: None,
            show_sidebar: true,
            stim_options: EventOptions::default(),
            shortcuts_open: false,
            about_open: false,
            settings_open: false,
            disk_cache,
            trimmed: None,
            info_open: false,
            channel_types_open: false,
            channel_types_filter: String::new(),
            filters_on: false,
            filters_open: false,
            filter_fields: filters_ui::Fields::default(),
            calibrate_open: false,
            go_to_open: false,
            go_to: GoToField::default(),
            windows: Windows::default(),
            start: StartScreen::default(),
            // As the window opens.
            title: APP_NAME.to_owned(),
            dialog_answers: None,
            file_dialog: None,
            leaving: None,
            notice: None,
            told_no_cache: false,
            update_check: None,
            update_offer: None,
            closing: false,
            app_mode: AppMode::new(),
            theme_applied: None,
            accent_applied: None,
            focused: false,
            opened: None,
        };
        if let Some(path) = path {
            app.open(ctx, path);
        }
        app
    }

    /// Takes over the native menu bar, already installed: its items act from now on, and
    /// its shortcuts no longer reach egui. Without one, [`Menus::Native`] draws the menu bar
    /// with egui.
    pub fn set_native_menu(&mut self, mut menu: NativeMenu) {
        // Before the first frame, while the window is still hidden.
        menu.show_bar(!self.menu_bar_hidden());
        self.native_menu = Some(menu);
    }

    /// The density of the monitor the window is on: as calibrated, as the system reports
    /// it, or nominal (see [`density`]). The monitor is looked up again when its size or the
    /// system's scale changes, and on macOS when the window moves (to another screen,
    /// maybe, or as the laptop's lid closes). Nominal while the window's monitor isn't
    /// known.
    fn monitor_density(&mut self, ctx: &egui::Context) -> Density {
        let (size, native, position) = ctx.input(|i| {
            let viewport = i.viewport();
            (
                viewport.monitor_size,
                viewport.native_pixels_per_point,
                viewport.outer_rect.map(|r| r.min),
            )
        });
        let query = (size, native, position.filter(|_| self.chrome.is_some()));
        if self
            .monitor
            .as_ref()
            .is_none_or(|(asked, _)| *asked != query)
        {
            let monitor = match &self.chrome {
                Some(chrome) => chrome.monitor(),
                None => size.map(|size| {
                    let pixels = (size * ctx.pixels_per_point()).round();
                    let pixels = [pixels.x as u32, pixels.y as u32];
                    let edids = if self.options.edids {
                        connected_edids()
                    } else {
                        Vec::new()
                    };
                    match_edid(pixels, &edids).unwrap_or_else(|| Monitor::unknown(pixels))
                }),
            };
            self.monitor = Some((query, monitor));
        }
        let native = native.unwrap_or(1.0);
        match self.monitor.as_ref().and_then(|(_, m)| m.as_ref()) {
            Some(monitor) => density(monitor, &self.options.calibrations, native),
            None => Density::nominal(native),
        }
    }

    /// Whether the screen the window is on is calibrated.
    fn calibrated(&self) -> bool {
        self.monitor
            .as_ref()
            .and_then(|(_, m)| m.as_ref())
            .is_some_and(|m| self.options.calibrations.width_mm(&m.key).is_some())
    }

    /// Takes over the window's title bar, made transparent over the window's content: egui
    /// draws the header bar there from now on.
    pub fn set_chrome(&mut self, chrome: Chrome) {
        self.chrome = Some(chrome);
    }

    /// Whether the native menu bar takes its shortcuts before egui sees them.
    fn menu_takes_keys(&self) -> bool {
        self.native_menu.is_some() && self.keymap.platform().menu_takes_shortcuts()
    }

    /// The platform whose menu bar egui draws, if egui draws one.
    fn egui_menus(&self) -> Option<Platform> {
        match self.options.menus {
            Menus::Egui(platform) => Some(platform),
            Menus::Native if self.native_menu.is_some() => None,
            Menus::Native => Some(self.keymap.platform()),
        }
    }

    /// Opens the toolbar's menu button's menu: the system's below the button (Windows), or
    /// egui's, which closes if it is open.
    fn show_menu(&mut self, ctx: &egui::Context) {
        match (&self.native_menu, self.menu_button) {
            (Some(menu), Some(button)) if self.egui_menus().is_none() => {
                // egui's points are the window's logical pixels at a zoom factor of 1.
                menu.popup(button.left_bottom() * ctx.zoom_factor());
            }
            _ => {
                egui::Popup::toggle_id(ctx, toolbar::menu_id());
                ctx.request_repaint();
            }
        }
    }

    /// Whether the menu bar is hidden, its menus under the toolbar's menu button instead
    /// (Windows and Linux, unless Show Menu Bar is on).
    pub fn menu_bar_hidden(&self) -> bool {
        let platform = self.egui_menus().unwrap_or(self.keymap.platform());
        platform != Platform::Mac && !self.options.settings.menu_bar
    }

    /// Whether the sidebar is shown.
    pub fn sidebar_shown(&self) -> bool {
        self.show_sidebar
    }

    /// Whether the shortcut overview is open.
    pub fn shortcuts_open(&self) -> bool {
        self.shortcuts_open
    }

    /// Whether the Settings window is open.
    pub fn settings_open(&self) -> bool {
        self.settings_open
    }

    /// Whether the Recording Info window is open.
    pub fn info_open(&self) -> bool {
        self.info_open
    }

    /// Whether the Channel Types window is open.
    pub fn channel_types_open(&self) -> bool {
        self.channel_types_open
    }

    pub fn filters_open(&self) -> bool {
        self.filters_open
    }

    pub fn calibrate_open(&self) -> bool {
        self.calibrate_open
    }

    pub fn settings(&self) -> &Settings {
        &self.options.settings
    }

    /// The GPU the traces are drawn on.
    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// Changes the settings and applies them at once: the tile cache and GPU budgets (a
    /// smaller one evicts) and the default window for ⌘0 and recordings opened from now
    /// on; the theme from the next frame.
    pub fn set_settings(&mut self, settings: Settings) {
        let settings = settings.clamped();
        self.options.settings = settings.clone();
        self.gpu.set_budget(settings.gpu_memory_bytes());
        if let State::Ready(viewer) = &mut self.state {
            viewer.cache().set_budget(settings.tile_cache_bytes());
            viewer.apply_settings(&settings);
        }
        self.sync_filters();
    }

    /// Whether the open recording's channels are filtered with their types' cutoffs.
    pub fn filters_on(&self) -> bool {
        self.filters_on
    }

    /// Filters the open recording's channels with their types' cutoffs, or shows them as
    /// recorded.
    pub fn set_filters_on(&mut self, on: bool) {
        self.filters_on = on;
        self.sync_filters();
    }

    fn sync_filters(&mut self) {
        let filters = self
            .filters_on
            .then(|| self.options.settings.filters.clone());
        if let State::Ready(viewer) = &mut self.state {
            viewer.set_filters(filters);
        }
    }

    /// Has System follow `mode` (the system's app mode, read on Windows and Linux) instead
    /// of the system's theme as winit reports it, wherever the mode is known, and the
    /// selection the system's accent color.
    pub fn follow_app_mode(&mut self, mode: AppMode) {
        mode.refresh_accent();
        self.app_mode = mode;
    }

    /// Opens the files the system hands over through `inbox` (see [`crate::opened`]) as
    /// dropped ones: a recording replaces the open one, after asking about unsaved changes.
    pub fn receive_opened(&mut self, ctx: &egui::Context, inbox: Arc<Inbox>) {
        inbox.wake(ctx);
        self.opened = Some(inbox);
    }

    /// Applies the theme before the first frame, which the startup file dialog (opened
    /// while the second is built) leaves on screen: otherwise a forced theme, or the app
    /// mode's, would show as egui's default behind it. Call it once the app mode is known
    /// and the native menu attached. Starts the startup check for updates, if it is on and
    /// due.
    pub fn start(&mut self, ctx: &egui::Context) {
        self.apply_theme(ctx);
        if self.options.settings.check_updates
            && self.options.update_state.due(jiff::Timestamp::now())
        {
            self.check_for_updates(ctx, false);
        }
    }

    /// Starts a check for updates (one at a time). `manual` (from the menu) reports every
    /// answer; a startup check only offers a newer release that wasn't skipped.
    fn check_for_updates(&mut self, ctx: &egui::Context, manual: bool) {
        if let Some((_, reported)) = &mut self.update_check {
            *reported |= manual;
            return;
        }
        let Some(source) = &self.options.updates else {
            if manual {
                self.notice = Some((
                    UPDATE_FAILED.into(),
                    "This copy of Kymo has nowhere to check.".into(),
                ));
            }
            return;
        };
        let repaint = ctx.clone();
        let check = Check::start(source, move || repaint.request_repaint());
        self.update_check = Some((check, manual));
    }

    /// Picks up the answer of the check for updates, once it is there.
    fn poll_update(&mut self) {
        let Some((check, manual)) = &self.update_check else {
            return;
        };
        let Some(result) = check.poll() else {
            return;
        };
        let manual = *manual;
        self.update_check = None;
        if result.is_ok() {
            self.options.update_state.last_check = Some(jiff::Timestamp::now());
        }
        match result {
            Ok(Some(release))
                if release.is_newer() && (manual || self.options.update_state.offers(&release)) =>
            {
                self.update_offer = Some(release);
            }
            Ok(_) if manual => {
                self.notice = Some((
                    "Kymo Is Up to Date".into(),
                    format!("Kymo {} is the latest version.", update::current()),
                ));
            }
            Err(error) if manual => {
                self.notice = Some((UPDATE_FAILED.into(), error_text(&error)));
            }
            _ => {}
        }
    }

    /// Whether a check for updates is under way.
    pub fn checking_for_updates(&self) -> bool {
        self.update_check.is_some()
    }

    /// The newer release offered, until the offer is answered.
    pub fn update_offer(&self) -> Option<&Release> {
        self.update_offer.as_ref()
    }

    /// When the startup check last ran and the version skipped.
    pub fn update_state(&self) -> &UpdateState {
        &self.options.update_state
    }

    /// Offers the newer release, if there is one, once no question or notice is shown:
    /// Download opens its page in the browser, Skip This Version offers it no more at
    /// startup, Later (or Esc) leaves it for the next check.
    fn update_window(&mut self, ctx: &egui::Context) {
        let Some(release) = &self.update_offer else {
            return;
        };
        if self.leaving.is_some() || self.notice.is_some() {
            return;
        }
        #[derive(Clone, Copy)]
        enum Answer {
            Download,
            Skip,
            Later,
        }
        let mut answer = None;
        let modal = theme::modal(
            ctx,
            egui::Id::unique("kymo update"),
            "Update Available",
            320.0,
            |ui| {
                ui.label(format!(
                    "Kymo {} is available; you have {}. Download opens its page on GitHub.",
                    release.version,
                    update::current()
                ));
                ui.add_space(8.0);
                // The default, Download, at the right edge.
                theme::button_row(ui, |ui| {
                    if ui
                        .add(PushButton::new("Download").default_button().dialog())
                        .clicked()
                    {
                        answer = Some(Answer::Download);
                    }
                    if ui
                        .add(PushButton::new("Skip This Version").dialog())
                        .clicked()
                    {
                        answer = Some(Answer::Skip);
                    }
                    if ui
                        .add(PushButton::new("Later").cancel_button().dialog())
                        .clicked()
                    {
                        answer = Some(Answer::Later);
                    }
                });
            },
        );
        if answer.is_none() && modal.close {
            answer = Some(Answer::Later);
        }
        match answer {
            Some(Answer::Download) => ctx.open_url(egui::OpenUrl::new_tab(release.url())),
            Some(Answer::Skip) => {
                self.options.update_state.skipped = Some(release.version.clone());
            }
            Some(Answer::Later) | None => {}
        }
        if answer.is_some() {
            self.update_offer = None;
        }
    }

    /// Whether a question, notice, update offer or file dialog holds the window until it is
    /// answered.
    fn asking(&self) -> bool {
        self.leaving.is_some()
            || self.notice.is_some()
            || self.update_offer.is_some()
            || self.file_dialog.is_some()
    }

    /// Applies the theme setting to egui, the title bar and the native menus, when it, the
    /// system's theme or the app mode changed. Again on a change of the system's: Windows
    /// puts the title bar back to the system's mode then, whatever the window was set to.
    /// Following an app mode, System is applied as Light or Dark. On macOS with the native
    /// menus the system's appearance comes from AppKit instead, and is applied to egui
    /// only: the window and the menus follow the system themselves (and so winit keeps
    /// waking Kymo when it changes). The light and dark looks are made again when the
    /// accent color changed.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        let accent = self.app_mode.accent();
        if self.accent_applied != Some(accent) {
            self.accent_applied = Some(accent);
            theme::apply(ctx, accent);
        }
        let theme = self.options.settings.theme;
        let appkit = cfg!(target_os = "macos") && self.native_menu.is_some();
        let app_dark = if appkit {
            appkit_dark(theme)
        } else {
            self.app_mode.dark()
        };
        let now = (theme, ctx.system_theme(), app_dark);
        if self.theme_applied == Some(now) {
            return;
        }
        self.theme_applied = Some(now);
        let shown = match (theme, app_dark) {
            (Theme::System, Some(true)) => Theme::Dark,
            (Theme::System, Some(false)) => Theme::Light,
            (theme, _) => theme,
        };
        let window = if appkit { theme } else { shown };
        ctx.set_theme(shown.preference());
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(window.window()));
        if let Some(menu) = &self.native_menu {
            menu.set_theme(window);
        }
        // Back to System from a forced theme, AppKit tells the system's appearance now
        // that the menus no longer force one on the application.
        if appkit
            && theme == Theme::System
            && app_dark.is_none()
            && let Some(dark) = appkit_dark(theme)
        {
            let shown = if dark { Theme::Dark } else { Theme::Light };
            ctx.set_theme(shown.preference());
            self.theme_applied = Some((theme, ctx.system_theme(), Some(dark)));
        }
    }

    /// The colors picked for annotation descriptions.
    pub fn annotation_colors(&self) -> &AnnotationColors {
        &self.options.annotation_colors
    }

    /// Whether the About window is open.
    pub fn about_open(&self) -> bool {
        self.about_open
    }

    fn menu_state(&self, ctx: &egui::Context) -> AppMenuState {
        let viewer = self.viewer();
        AppMenuState {
            ready: matches!(self.state, State::Ready(_)),
            dialog: self.file_dialog.is_some(),
            overlay: self.windows.active().is_some(),
            typing: ctx.text_edit_focused(),
            editing: viewer.is_some_and(Viewer::editing),
            selected: viewer.is_some_and(|v| v.selected().is_some()),
            channels_selected: viewer.is_some_and(|v| !v.view().selected().is_empty()),
            bad_channels: viewer.is_some_and(|v| v.view().bad_channels().next().is_some()),
            dragging: viewer.is_some_and(Viewer::dragging),
            measured: viewer.is_some_and(Viewer::measured),
            can_undo: viewer.is_some_and(|v| v.history().can_undo()),
            can_redo: viewer.is_some_and(|v| v.history().can_redo()),
            sidebar: self.show_sidebar,
            menu_bar: self.options.settings.menu_bar,
            menu_button: self.menu_button.is_some(),
            status_bar: self.options.settings.status_bar,
            scale_bars: self.options.settings.scale_bars,
            minimap: self.options.settings.minimap,
            clock_time: self.options.settings.clock_time,
            paper_scale: self.options.settings.paper_scale,
            playback_speed: self.options.settings.playback_speed,
            playable: viewer.is_some_and(Viewer::playable),
            playing: viewer.is_some_and(Viewer::playing),
            filters: self.filters_on && viewer.is_some(),
            start_time: viewer.is_none_or(Viewer::has_start_time),
            stim: viewer.is_some_and(Viewer::has_stim),
            shown: viewer.is_some_and(|v| v.legend().shown_count().0 > 0),
            // Not looked for during a drag, which changes the store every frame.
            mergeable: viewer.is_some_and(|v| !v.dragging() && v.can_merge()),
            stim_options: self.stim_options,
            recent: self.options.recent.labels(),
        }
    }

    /// Settings, Keyboard Shortcuts and About, those that are open.
    fn open_overlays(&self) -> Vec<Overlay> {
        Overlay::ALL
            .into_iter()
            .filter(|&overlay| match overlay {
                Overlay::Settings => self.settings_open,
                Overlay::Shortcuts => self.shortcuts_open,
                Overlay::About => self.about_open,
                Overlay::GoToTime => self.go_to_open,
                Overlay::RecordingInfo => self.info_open,
                Overlay::ChannelTypes => self.channel_types_open,
                Overlay::Filters => self.filters_open,
                Overlay::CalibrateScreen => self.calibrate_open,
            })
            .collect()
    }

    /// Brings `overlay`'s window in front and makes it the active one, as choosing an open
    /// window again does.
    fn bring_to_front(&mut self, ctx: &egui::Context, overlay: Overlay) {
        overlay.bring_to_front(ctx);
        self.windows.activate(Some(overlay));
    }

    /// The window that has the keyboard: one over the recording, or the main window (`None`).
    pub fn active_window(&self) -> Option<Overlay> {
        self.windows.active()
    }

    /// Where the focus ring was drawn last frame, if it was.
    pub fn focus_ring(&self) -> Option<egui::Rect> {
        self.windows.ring_rect()
    }

    fn overlay_open(&mut self, overlay: Overlay) -> &mut bool {
        match overlay {
            Overlay::Settings => &mut self.settings_open,
            Overlay::Shortcuts => &mut self.shortcuts_open,
            Overlay::About => &mut self.about_open,
            Overlay::GoToTime => &mut self.go_to_open,
            Overlay::RecordingInfo => &mut self.info_open,
            Overlay::ChannelTypes => &mut self.channel_types_open,
            Overlay::Filters => &mut self.filters_open,
            Overlay::CalibrateScreen => &mut self.calibrate_open,
        }
    }

    /// The recording on screen, if there is one.
    pub fn viewer(&self) -> Option<&Viewer> {
        match &self.state {
            State::Ready(viewer) => Some(viewer),
            _ => None,
        }
    }

    /// The recording on screen, if there is one, to change.
    pub fn viewer_mut(&mut self) -> Option<&mut Viewer> {
        match &mut self.state {
            State::Ready(viewer) => Some(viewer),
            _ => None,
        }
    }

    /// Why the last recording couldn't be opened.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            State::Failed { error, .. } => Some(error),
            _ => None,
        }
    }

    /// The window title: the recording's file name, with "(edited)" while its annotations
    /// differ from the opened ones, and the app's name.
    pub fn title(&self) -> String {
        let Some(path) = self.current_path() else {
            return APP_NAME.to_owned();
        };
        let edited = if self.viewer().is_some_and(Viewer::edited) {
            " (edited)"
        } else {
            ""
        };
        format!("{}{edited} – {APP_NAME}", file_name(path))
    }

    /// The title last sent to the window, which [`title`](Self::title) gives at the end of
    /// each frame.
    pub fn window_title(&self) -> &str {
        &self.title
    }

    /// Opens `path` on a background thread, with its tile service. With the disk cache off,
    /// its pyramids and the reader's scratch files are kept in memory.
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        // The windows about the recording open until now, even where the next one opens too
        // fast for a frame without a recording.
        self.go_to_open = false;
        self.info_open = false;
        self.filters_open = false;
        let dir = (!self.options.settings.disk_cache_off())
            .then(|| self.options.sidecar_dir.clone())
            .flatten();
        let store = match &dir {
            Some(dir) => PyramidStore::Sidecar { dir: dir.clone() },
            None => PyramidStore::Memory,
        };
        let repaint = ctx.clone();
        let tiles = ctx.clone();
        let mut service_options = ServiceOptions::new(store);
        service_options.cache_budget = self.options.settings.tile_cache_bytes();
        let open = move |path: &Path| -> Result<Opened> {
            let document = document::open_with(path, dir.as_deref())?;
            let service =
                TileService::new(document.recording.clone(), service_options, move || {
                    tiles.request_repaint()
                })?;
            Ok((document, service))
        };
        self.state = State::Loading(Loading::start(path, open, move || {
            repaint.request_repaint();
        }));
    }

    /// Keeps the disk cache within its limit: trims it at startup (to what it may hold once
    /// Kymo has quit, which removes what a session that crashed left behind), when the open
    /// recording's sidecar changes (another recording opens, the open one closes or its
    /// sidecar is complete) and when the limit does. Not while a recording opens, whose
    /// sidecar isn't known yet and must stay, nor while the cache is measured or cleared,
    /// which a later frame waits for.
    fn trim_disk_cache(&mut self, ctx: &egui::Context) {
        if matches!(self.state, State::Loading(_)) {
            return;
        }
        let settings = &self.options.settings;
        let limit = if self.trimmed.is_none() {
            settings.disk_cache_bytes_at_exit()
        } else {
            settings.disk_cache_bytes()
        };
        let paths = self.viewer().map(Viewer::sidecar_paths);
        let now = (paths.unwrap_or_default(), limit);
        if self.trimmed.as_ref() == Some(&now) {
            return;
        }
        let repaint = ctx.clone();
        let keep = now.0.clone();
        if self
            .disk_cache
            .trim(now.1, keep, move || repaint.request_repaint())
        {
            self.trimmed = Some(now);
        }
    }

    /// Closes the recording and trims the disk cache to what it may hold once Kymo has quit,
    /// keeping nothing open, so Off and Session leave no cache behind. On quitting, on the
    /// UI thread, as there are no frames left to wait in.
    fn close_for_exit(&mut self) {
        self.state = State::Empty;
        if let Some(dir) = &self.options.sidecar_dir {
            let limit = self.options.settings.disk_cache_bytes_at_exit();
            let _ = kymo_core::cache::trim(dir, limit, &[]);
        }
    }

    /// The Filters window, applying what it changes at once.
    fn show_filters(&mut self, ctx: &egui::Context) {
        let recording = self
            .viewer()
            .filter(|_| Overlay::Filters.shows(ctx, self.filters_open))
            .map(|v| filters_ui::types_of(&v.document().recording, v.view()))
            .unwrap_or_default();
        let mut on = self.filters_on;
        let mut settings = self.options.settings.clone();
        filters_window(
            ctx,
            &mut self.filters_open,
            &mut on,
            &mut settings.filters,
            &settings.types,
            &recording,
            &mut self.filter_fields,
        );
        if settings.filters != self.options.settings.filters {
            self.set_settings(settings);
        }
        if on != self.filters_on {
            self.set_filters_on(on);
        }
    }

    /// The memory the open recording's overviews take when kept in memory, as with the disk
    /// cache off: its pyramids and the time tables of grids on their own time stamps.
    fn overview_bytes(&self) -> Option<u64> {
        let viewer = self.viewer()?;
        let recording = &viewer.document().recording;
        let times: u64 = recording
            .grids()
            .iter()
            .filter_map(|grid| match grid.timebase() {
                kymo_core::Timebase::Irregular { times, .. } => Some(times.size_bytes()),
                _ => None,
            })
            .sum();
        Some(viewer.overview_bytes() + times)
    }

    /// One frame: picks up a finished open, handles keys, and draws the window.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Before any control is shown, so the focus moves before they read it.
        let open = self.open_overlays();
        self.windows
            .begin_frame(&ctx, &open, self.viewer().is_some());
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        if focused && !self.focused {
            self.app_mode.refresh_accent();
        }
        self.focused = focused;
        self.apply_theme(&ctx);
        self.poll_loading();
        self.poll_update();
        self.poll_file_dialog(&ctx);
        // The window's close button, or Quit's own request: unsaved changes are asked about.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.closing
            && self.viewer().is_some_and(Viewer::edited)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.leaving = Some(Leave::Quit);
        }
        // Finder starts an app bundle without arguments and hands over the file it was
        // started for.
        self.take_opened(&ctx);

        let mut actions = self
            .native_menu
            .as_mut()
            .map(NativeMenu::poll)
            .unwrap_or_default();
        actions.extend(self.key_actions(&ctx));
        // AppKit's points are egui's at a zoom factor of 1.
        let insets = self.chrome.as_ref().map(|chrome| {
            chrome.follow_full_screen();
            chrome.follow_live_resize();
            chrome.insets().scaled(1.0 / ctx.zoom_factor())
        });
        if let (Some(chrome), Some(insets)) = (&self.chrome, insets)
            && title_bar::drag_strip(ui, insets.top)
        {
            chrome.double_click();
        }
        if let Some(platform) = self.egui_menus()
            && !self.menu_bar_hidden()
        {
            let state = self.menu_state(&ctx);
            egui::Panel::top("menu bar").show(ui, |ui| {
                actions.extend(egui_menu_bar(ui, platform, &state));
            });
        }
        // Without macOS's unified title bar, the toolbar is a bar of its own under the menu
        // bar, across the window.
        if insets.is_none() {
            let state = self.menu_state(&ctx);
            let recording = matches!(self.state, State::Ready(_));
            let menu = self.menu_bar_hidden().then(|| match self.egui_menus() {
                Some(platform) => MenuButton::Egui(platform),
                None => MenuButton::Native,
            });
            let (action, menu_button) =
                toolbar::panel(ui, recording, menu, &state, self.keymap.platform());
            actions.extend(action);
            self.menu_button = menu_button;
        } else {
            self.menu_button = None;
        }
        for action in actions {
            self.perform(&ctx, action);
        }
        self.take_dropped(&ctx);
        shortcuts_window(&ctx, &mut self.shortcuts_open, self.keymap.platform());
        about_window(&ctx, &mut self.about_open, self.gpu.adapter());
        if self.viewer().is_none() {
            self.go_to_open = false;
            self.info_open = false;
            self.filters_open = false;
        }
        if let State::Ready(viewer) = &self.state {
            let document = viewer.document();
            info_window(&ctx, &mut self.info_open, &document.path, viewer.summary());
        }
        if let Some(seconds) = go_to_window(&ctx, &mut self.go_to_open, &mut self.go_to)
            && let State::Ready(viewer) = &mut self.state
        {
            viewer.go_to(seconds);
        }
        self.trim_disk_cache(&ctx);
        let repaint = ctx.clone();
        self.disk_cache
            .follow(self.settings_open, move || repaint.request_repaint());
        let mut settings = self.options.settings.clone();
        let mut clear_cache = false;
        let overview = self.settings_open.then(|| self.overview_bytes()).flatten();
        let calibrated = self.calibrated();
        let native_pixels_per_point = ctx
            .input(|i| i.viewport().native_pixels_per_point)
            .unwrap_or(1.0);
        if settings_window(
            &ctx,
            &mut self.settings_open,
            &mut settings,
            &mut self.channel_types_open,
            DiskCacheRow {
                cache: &self.disk_cache,
                overview,
                clear: &mut clear_cache,
            },
            CalibrateRow {
                calibrated,
                open: &mut self.calibrate_open,
            },
        ) {
            self.set_settings(settings);
            self.apply_theme(&ctx);
        }
        if clear_cache {
            let keep = self.viewer().map(Viewer::sidecar_paths).unwrap_or_default();
            let repaint = ctx.clone();
            self.disk_cache
                .clear(keep, move || repaint.request_repaint());
        }
        let monitor = self.monitor.as_ref().and_then(|(_, m)| m.as_ref());
        calibrate_window(
            &ctx,
            &mut self.calibrate_open,
            monitor.map(|monitor| Screen {
                monitor,
                calibrations: &mut self.options.calibrations,
                native_pixels_per_point,
            }),
        );
        let mut settings = self.options.settings.clone();
        let recording_types = self.viewer().map(|v| v.view().kinds()).unwrap_or_default();
        let high_passed = self
            .viewer()
            .filter(|_| Overlay::ChannelTypes.shows(&ctx, self.channel_types_open))
            .map(Viewer::high_passed_types)
            .unwrap_or_default();
        if channel_types_window(
            &ctx,
            &mut self.channel_types_open,
            &mut settings.types,
            (&recording_types, &high_passed),
            &mut self.channel_types_filter,
        ) {
            self.set_settings(settings);
        }
        self.show_filters(&ctx);
        if self.native_menu.is_some() {
            let state = self.menu_state(&ctx);
            let bar = !self.menu_bar_hidden();
            if let Some(menu) = &mut self.native_menu {
                menu.update(&state);
                menu.show_bar(bar);
            }
        }

        let mut picked = None;
        let mut asked = None;
        let start_keys = self.viewer().is_none()
            && !self.asking()
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(&ctx)
            && self.windows.active().is_none();
        // Whatever is opening or open, the list changes order: the row the arrow keys moved
        // to goes, even where a recording opened too fast for a frame of Opening… to show.
        if !matches!(self.state, State::Empty | State::Failed { .. }) {
            self.start.deselect();
        }
        // The toolbar unified with the title bar, its buttons as the menus have them now.
        let name = self
            .viewer()
            .map(|viewer| file_name(&viewer.document().path));
        let toolbar = insets.map(|insets| {
            let bar = TitleBar {
                height: insets.top,
                left: insets.left,
                recording: matches!(self.state, State::Ready(_)),
                title: name.as_deref(),
                sidebar_hidden: 0.0,
            };
            (bar, self.menu_state(&ctx))
        });
        if let Some(chrome) = &self.chrome {
            chrome.set_edited(self.viewer().is_some_and(Viewer::edited));
        }
        let platform = self.keymap.platform();
        let mut toolbar_action = None;
        let mut draw_toolbar = |ui: &mut Ui, sidebar_hidden: f32| {
            if let Some((bar, state)) = &toolbar {
                let bar = TitleBar {
                    sidebar_hidden,
                    ..*bar
                };
                toolbar_action = title_bar::show(ui, bar, state, platform);
            }
        };
        let density = self.monitor_density(ui.ctx());
        // Without a sidebar, the whole window is the main area, in its color.
        let central = egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).fill(theme::content_fill(ui.visuals())));
        match &mut self.state {
            State::Ready(viewer) => {
                let top_bar = insets.map(|insets| TopBar {
                    height: insets.top,
                    draw: &mut draw_toolbar,
                });
                viewer.set_density(density);
                let shown = viewer.show(
                    ui,
                    &self.gpu,
                    &self.keymap,
                    self.show_sidebar,
                    &mut self.options.annotation_colors,
                    top_bar,
                );
                asked = shown.action;
                if shown.channel_types {
                    self.channel_types_open = true;
                }
                if let Some(kind) = shown.filter {
                    self.filters_open = true;
                    self.filter_fields.focus(kind);
                    Overlay::Filters.bring_to_front(ui.ctx());
                    self.windows.activate(Some(Overlay::Filters));
                }
                // In front too if it was open, as choosing it again brings a window.
                if shown.calibrate {
                    self.calibrate_open = true;
                    Overlay::CalibrateScreen.bring_to_front(ui.ctx());
                    self.windows.activate(Some(Overlay::CalibrateScreen));
                }
                if let Some(types) = shown.types {
                    self.options.settings.types = types;
                }
                if let Some(height) = shown.minimap_height {
                    self.options.settings.minimap_height = height;
                }
                if let Some(signals) = shown.minimap_signals {
                    self.options.settings.minimap_signals = signals;
                }
            }
            State::Empty => {
                draw_toolbar(ui, 1.0);
                central.show(ui, |ui| {
                    picked = self.start.show(ui, &self.options.recent, None, start_keys);
                });
            }
            State::Loading(loading) => {
                let text = format!("Opening {}…", loading.path().display());
                draw_toolbar(ui, 1.0);
                central.show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spinner();
                            ui.label(text);
                        });
                    });
                });
            }
            State::Failed { error, .. } => {
                draw_toolbar(ui, 1.0);
                central.show(ui, |ui| {
                    picked = self
                        .start
                        .show(ui, &self.options.recent, Some(error), start_keys);
                });
            }
        }
        match picked {
            Some(Picked::Open) => self.leave(&ctx, Leave::Open),
            Some(Picked::Recent(index)) => self.perform(&ctx, Action::OpenRecent(index as u8)),
            Some(Picked::Remove(index)) => {
                if let Some(path) = self.options.recent.get(index).map(Path::to_owned) {
                    self.options.recent.remove(&path);
                }
            }
            None => {}
        }
        for action in asked.into_iter().chain(toolbar_action) {
            self.perform(&ctx, action);
        }
        self.drop_hint(&ctx);
        self.unsaved_question(&ctx);
        self.notice_window(&ctx);
        self.update_window(&ctx);
        // Once every control is shown; in the main window only on the start screen, where
        // the keys aren't the recording's.
        self.windows.end_frame(&ctx);
        let title = self.title();
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// Carries out `action`, unless it is disabled now.
    pub fn perform(&mut self, ctx: &egui::Context, action: Action) {
        // Esc and ⌘W close the active window, if it is one over the recording; Esc takes
        // back a drag before that.
        let dragging = self.viewer().is_some_and(Viewer::dragging);
        let closes = action == Action::Close || action == Action::Deselect && !dragging;
        if closes && let Some(active) = self.windows.active() {
            *self.overlay_open(active) = false;
            return;
        }
        let state = self.menu_state(ctx);
        if !state.enabled(action) {
            // Esc with nothing to take back or deselect.
            if action == Action::Deselect
                && let Some(chrome) = &self.chrome
            {
                chrome.escape();
            }
            return;
        }
        match action {
            // A text field with the keyboard undoes its own typing, and selects its own text;
            // on macOS the menu takes ⌘Z and ⌘A before the field sees them, so they are
            // handed on.
            Action::Undo | Action::Redo | Action::SelectAllChannels if state.typing => {
                if let Some(event) = text_field_key(action) {
                    ctx.input_mut(|i| i.events.push(event));
                }
            }
            Action::Open => self.leave(ctx, Leave::Open),
            Action::OpenRecent(index) => {
                if let Some(path) = self.options.recent.get(usize::from(index)) {
                    self.leave(ctx, Leave::OpenPath(path.to_owned()));
                }
            }
            Action::ClearRecent => self.options.recent.clear(),
            Action::Close => self.leave(ctx, Leave::Close),
            Action::SaveAnnotations => self.save_annotations(ctx, None),
            Action::ExportShownAnnotations => {
                if let Some(path) = self.viewer().map(|v| export_path(&v.save_path())) {
                    self.ask(ctx, Dialog::Export(path));
                }
            }
            Action::LoadAnnotations => self.ask(ctx, Dialog::Load),
            Action::SaveChannels => {
                if let Some(path) = self.viewer().map(Viewer::channels_path) {
                    self.ask(ctx, Dialog::SaveChannels(path));
                }
            }
            Action::LoadChannels => {
                if let Some(path) = self.viewer().map(Viewer::channels_path) {
                    self.ask(ctx, Dialog::LoadChannels(path));
                }
            }
            Action::Quit => self.leave(ctx, Leave::Quit),
            Action::Shortcuts => self.shortcuts_open = !self.shortcuts_open,
            Action::RecordingInfo => self.info_open = !self.info_open,
            Action::About => {
                self.about_open = true;
                self.bring_to_front(ctx, Overlay::About);
            }
            Action::CheckForUpdates => self.check_for_updates(ctx, true),
            Action::ToggleSidebar => self.show_sidebar = !self.show_sidebar,
            Action::ToggleStatusBar => self.set_settings(Settings {
                status_bar: !self.options.settings.status_bar,
                ..self.options.settings.clone()
            }),
            Action::ToggleMenuBar => self.set_settings(Settings {
                menu_bar: !self.options.settings.menu_bar,
                ..self.options.settings.clone()
            }),
            Action::ShowMenu => self.show_menu(ctx),
            Action::ToggleScaleBars => self.set_settings(Settings {
                scale_bars: !self.options.settings.scale_bars,
                ..self.options.settings.clone()
            }),
            Action::ToggleMinimap => self.set_settings(Settings {
                minimap: !self.options.settings.minimap,
                ..self.options.settings.clone()
            }),
            Action::ToggleClockTime => self.set_settings(Settings {
                clock_time: !self.options.settings.clock_time,
                ..self.options.settings.clone()
            }),
            Action::TogglePaperScale => self.set_settings(Settings {
                paper_scale: !self.options.settings.paper_scale,
                ..self.options.settings.clone()
            }),
            Action::PlaybackSpeed(speed) => self.set_settings(Settings {
                playback_speed: speed,
                ..self.options.settings.clone()
            }),
            Action::ToggleFilters => {
                let filters = &self.options.settings.filters;
                if self.filters_on || self.viewer().is_some_and(|v| v.filtered_by(filters)) {
                    self.set_filters_on(!self.filters_on);
                } else {
                    self.perform(ctx, Action::Filters);
                }
            }
            Action::Filters => {
                self.filters_open = true;
                self.bring_to_front(ctx, Overlay::Filters);
            }
            // In front too if it was open, behind Channel Types, which opens over it.
            Action::Settings => {
                self.settings_open = true;
                self.bring_to_front(ctx, Overlay::Settings);
            }
            Action::GoToTime => {
                if let Some(viewer) = self.viewer() {
                    let start = viewer.view().start();
                    let wall = viewer.wall_clock();
                    let text = wall.map_or_else(|| format_duration(start), |w| w.text(start));
                    self.go_to = GoToField::new(text, wall);
                    self.go_to_open = true;
                    self.bring_to_front(ctx, Overlay::GoToTime);
                }
            }
            _ => {
                if let Some(options) = action.stim_options(self.stim_options) {
                    self.stim_options = options;
                    if let State::Ready(viewer) = &mut self.state {
                        viewer.set_stim_options(options);
                    }
                } else if let State::Ready(viewer) = &mut self.state {
                    viewer.apply(action);
                }
            }
        }
    }

    /// The actions of this frame's key presses, unless a text field has the keyboard. Esc
    /// with a menu or popup open only closes it, and Space picks from it. While a window over
    /// the recording is active, it has the keys without ⌘ (Ctrl), as the system's active
    /// window does, but Esc (which closes it) and F10 (the menus').
    fn key_actions(&self, ctx: &egui::Context) -> Vec<Action> {
        if ctx.text_edit_focused() || self.asking() {
            return Vec::new();
        }
        let window = self.windows.active().is_some();
        let ignored = |action: Action, modifiers: egui::Modifiers, repeat: bool| {
            let to_window = window
                && !modifiers.command
                && !matches!(action, Action::Deselect | Action::ShowMenu);
            // Holding Space plays or pauses once.
            to_window || repeat && action == Action::TogglePlayback
        };
        // Esc in a text field: egui took the keyboard back before this frame's widgets.
        let popup = egui::Popup::is_any_open(ctx) || self.viewer().is_some_and(Viewer::was_typing);
        let actions: Vec<Action> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match *event {
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } if self.menu_takes_keys() => self
                        .keymap
                        .egui_action(key, modifiers)
                        .filter(|&a| !ignored(a, modifiers, repeat)),
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } => self
                        .keymap
                        .action(key, modifiers)
                        .filter(|&a| !ignored(a, modifiers, repeat)),
                    _ => None,
                })
                .collect()
        });
        actions
            .into_iter()
            .filter(|&a| !(popup && matches!(a, Action::Deselect | Action::TogglePlayback)))
            .collect()
    }

    fn pick_and_open(&mut self, ctx: &egui::Context) {
        self.ask(ctx, Dialog::Open);
    }

    /// The dialog that opens a recording, not yet shown.
    fn open_dialog(&self) -> rfd::AsyncFileDialog {
        let mut files = rfd::AsyncFileDialog::new();
        if let Some(dir) = self.current_path().and_then(Path::parent) {
            files = files.set_directory(dir);
        }
        files
            .set_title("Open a Recording")
            // The first filter is the one selected when the dialog opens.
            .add_filter(
                "All Supported File Types",
                &[
                    "edf", "bdf", "vhdr", "set", "gdf", "fif", "xdf", "bvrh", "EDF", "BDF", "VHDR",
                    "SET", "GDF", "FIF", "XDF", "BVRH",
                ],
            )
            .add_filter("BDF", &["bdf", "BDF"])
            .add_filter("BrainVision", &["vhdr", "VHDR"])
            .add_filter("BVRF", &["bvrh", "BVRH"])
            .add_filter("EDF", &["edf", "EDF"])
            .add_filter("EEGLAB", &["set", "SET"])
            .add_filter("FIFF", &["fif", "FIF"])
            .add_filter("GDF", &["gdf", "GDF"])
            .add_filter("XDF", &["xdf", "XDF"])
            .add_filter("All Files", &["*"])
    }

    /// Answers the next file dialogs with `answers`, in order, instead of showing the
    /// system's; `None` cancels one. For tests.
    pub fn answer_file_dialogs(&mut self, answers: impl IntoIterator<Item = Option<PathBuf>>) {
        self.dialog_answers = Some(answers.into_iter().collect());
    }

    /// Asks for a path with `dialog`, and acts on the answer once it comes (see
    /// [`answered`](Self::answered)). The dialog opens at the end of the frame, as a sheet
    /// on the window on macOS, and doesn't block: a blocking one would run AppKit's modal
    /// loop inside winit's event handler, which then panics on the events it queued.
    fn ask(&mut self, ctx: &egui::Context, dialog: Dialog) {
        if self.file_dialog.is_some() {
            return;
        }
        if let Some(answers) = &mut self.dialog_answers {
            let path = answers.pop_front().flatten();
            self.answered(ctx, dialog, path);
            return;
        }
        self.file_dialog = Some(FileDialog::Asked(dialog));
    }

    /// Opens the file dialog asked for during the frame, with `parent` as its window.
    pub fn show_file_dialog(&mut self, ctx: &egui::Context, parent: &eframe::Frame) {
        // Only one asked for: one on screen stays.
        let asked = self
            .file_dialog
            .take_if(|d| matches!(d, FileDialog::Asked(_)));
        let Some(FileDialog::Asked(dialog)) = asked else {
            return;
        };
        let files = self.dialog(&dialog).set_parent(parent);
        let answer: DialogFuture = match dialog {
            Dialog::Open | Dialog::Load | Dialog::LoadChannels(_) => Box::pin(files.pick_file()),
            Dialog::Save(..) | Dialog::Export(_) | Dialog::SaveChannels(_) => {
                Box::pin(files.save_file())
            }
        };
        self.file_dialog = Some(FileDialog::Shown(dialog, answer));
        // Polled once, so that the answer wakes the next frame.
        self.poll_file_dialog(ctx);
    }

    /// Acts on the open file dialog's answer, once it came.
    fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some(FileDialog::Shown(dialog, mut answer)) = self.file_dialog.take() else {
            return;
        };
        let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
        match answer.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(file) => {
                self.answered(ctx, dialog, file.map(|f| f.path().to_owned()));
            }
            Poll::Pending => self.file_dialog = Some(FileDialog::Shown(dialog, answer)),
        }
    }

    /// Acts on the path `dialog` picked; `None` if it was canceled.
    fn answered(&mut self, ctx: &egui::Context, dialog: Dialog, path: Option<PathBuf>) {
        let Some(path) = path else {
            return;
        };
        match dialog {
            Dialog::Open => self.open(ctx, path),
            Dialog::Save(_, then) => {
                if self.save_annotations_to(&path)
                    && let Some(leave) = then
                {
                    self.go(ctx, leave);
                }
            }
            Dialog::Export(_) => {
                self.export_shown_to(&path);
            }
            Dialog::Load => {
                self.load_annotations_from(&path);
            }
            Dialog::SaveChannels(_) => {
                self.save_channels_to(&path);
            }
            Dialog::LoadChannels(_) => {
                self.load_channels_from(&path);
            }
        }
    }

    /// The system's dialog for `dialog`, not yet shown.
    fn dialog(&self, dialog: &Dialog) -> rfd::AsyncFileDialog {
        let mut files = rfd::AsyncFileDialog::new();
        if let Some(dir) = self.current_path().and_then(Path::parent) {
            files = files.set_directory(dir);
        }
        let save = |files: rfd::AsyncFileDialog, title: &str, suggested: &Path| {
            let mut files = files.set_title(title).add_filter("Events Table", &["tsv"]);
            if let Some(dir) = suggested.parent() {
                files = files.set_directory(dir);
            }
            if let Some(name) = suggested.file_name() {
                files = files.set_file_name(name.to_string_lossy());
            }
            files
        };
        match dialog {
            Dialog::Open => self.open_dialog(),
            Dialog::Save(suggested, _) => save(files, "Save Annotations", suggested),
            Dialog::Export(suggested) => save(files, "Export Shown Annotations", suggested),
            Dialog::Load => files
                .set_title("Load Annotations")
                .add_filter("Events Table or MNE CSV", &["tsv", "csv", "TSV", "CSV"]),
            Dialog::SaveChannels(suggested) => {
                let mut files = files
                    .set_title("Save Channels")
                    .add_filter("Channels Table", &["tsv"]);
                if let Some(dir) = suggested.parent() {
                    files = files.set_directory(dir);
                }
                if let Some(name) = suggested.file_name() {
                    files = files.set_file_name(name.to_string_lossy());
                }
                files
            }
            Dialog::LoadChannels(suggested) => {
                let mut files = files
                    .set_title("Load Channels")
                    .add_filter("Channels Table", &["tsv", "TSV"]);
                if let Some(dir) = suggested.parent() {
                    files = files.set_directory(dir);
                }
                files
            }
        }
    }

    /// Opens a file dropped on the window (the first, if several): a BIDS `channels.tsv`
    /// (by its name, `…_channels.tsv`) is loaded as Load Channels… does, an annotation file
    /// (by its extension, as Load Annotations… takes them) into the open recording,
    /// anything else opened as a recording, as if picked with Open…. Ignored while a
    /// question, notice or update offer is shown.
    fn take_dropped(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        let Some(path) = dropped else {
            return;
        };
        if self.asking() {
            return;
        }
        self.open_file(ctx, path);
    }

    /// Opens a file the system handed over (the first, if several) as a dropped one (see
    /// [`take_dropped`](Self::take_dropped)). While a question, notice or update offer is
    /// shown, it waits.
    fn take_opened(&mut self, ctx: &egui::Context) {
        let Some(inbox) = &self.opened else {
            return;
        };
        if self.asking() || inbox.is_empty() {
            return;
        }
        let Some(path) = inbox.take().into_iter().next() else {
            return;
        };
        self.open_file(ctx, path);
    }

    /// Opens `path` as a recording, or loads it into the open one if it holds channels or
    /// annotations, by its name.
    fn open_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        if Format::of(&path).is_none() {
            self.leave(ctx, Leave::OpenPath(path));
        } else if self.viewer().is_some() && is_channels_file(&path) {
            self.load_channels_from(&path);
        } else if self.viewer().is_some() {
            self.load_annotations_from(&path);
        } else if is_channels_file(&path) {
            self.notice = Some((
                "Could Not Load the Channels".to_owned(),
                format!(
                    "{} holds channel types. Open a recording first and then drop the file onto it.",
                    file_name(&path)
                ),
            ));
        } else {
            self.notice = Some((
                "Could Not Load the Annotations".to_owned(),
                format!(
                    "{} holds annotations. Open a recording first and then drop the file onto it.",
                    file_name(&path)
                ),
            ));
        }
    }

    /// While files are dragged over the window, dims it and says what dropping does.
    fn drop_hint(&self, ctx: &egui::Context) {
        let hovered = ctx.input(|i| {
            (!i.raw.hovered_files.is_empty()).then(|| i.raw.hovered_files[0].path.clone())
        });
        let Some(path) = hovered else {
            return;
        };
        let annotations = path.as_deref().is_some_and(|p| Format::of(p).is_some());
        let channels = path.as_deref().is_some_and(is_channels_file);
        let text = if channels && self.viewer().is_some() {
            "Drop to Load Channels"
        } else if annotations && self.viewer().is_some() {
            "Drop to Load Annotations"
        } else {
            "Drop to Open"
        };
        let screen = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("kymo drop hint"),
        ));
        let visuals = ctx.global_style().visuals.clone();
        painter.rect_filled(screen, 0.0, visuals.extreme_bg_color.gamma_multiply(0.8));
        painter.rect_stroke(
            screen.shrink(12.0),
            8.0,
            egui::Stroke::new(2.0, visuals.selection.stroke.color),
            egui::StrokeKind::Inside,
        );
        painter.text(
            screen.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::TextStyle::Heading.resolve(&ctx.global_style()),
            visuals.strong_text_color(),
        );
    }

    /// Closes the recording, opens another, or quits, after asking what to do with unsaved
    /// changes to the annotations.
    fn leave(&mut self, ctx: &egui::Context, leave: Leave) {
        if self.viewer().is_some_and(Viewer::edited) && !self.closing {
            self.leaving = Some(leave);
        } else {
            self.go(ctx, leave);
        }
    }

    /// Closes the recording, opens another, or quits, without asking.
    fn go(&mut self, ctx: &egui::Context, leave: Leave) {
        match leave {
            Leave::Close => self.state = State::Empty,
            Leave::Open => self.pick_and_open(ctx),
            Leave::OpenPath(path) => self.open(ctx, path),
            Leave::Quit => {
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Whether Go to Time… is open.
    pub fn go_to_open(&self) -> bool {
        self.go_to_open
    }

    /// The recordings in File → Open Recent.
    pub fn recent(&self) -> &Recent {
        &self.options.recent
    }

    /// What waits for the answer to "Save the changes?", while it is asked.
    pub fn leaving(&self) -> Option<Leave> {
        self.leaving.clone()
    }

    /// The message shown in a window, if there is one: its title and text.
    pub fn notice(&self) -> Option<(&str, &str)> {
        self.notice.as_ref().map(|(t, s)| (t.as_str(), s.as_str()))
    }

    /// Whether the window may close now.
    pub fn closing(&self) -> bool {
        self.closing
    }

    /// Asks "Save the changes?" while something waits for the answer: Save… saves (and
    /// goes on unless the save dialog was canceled), Don't Save goes on, Cancel stays.
    fn unsaved_question(&mut self, ctx: &egui::Context) {
        let Some(leave) = self.leaving.clone() else {
            return;
        };
        let name = self
            .viewer()
            .map_or_else(String::new, |v| v.document().name());
        #[derive(PartialEq)]
        enum Answer {
            Save,
            DontSave,
            Cancel,
        }
        let mut answer = None;
        let modal = theme::modal(
            ctx,
            egui::Id::unique("kymo unsaved changes"),
            "Unsaved Changes",
            320.0,
            |ui| {
                ui.label(format!("Save the changes to the annotations of {name}?"));
                ui.label("They are lost if you don't save them.");
                ui.add_space(8.0);
                theme::button_row(ui, |ui| {
                    // From the right: Save…, Cancel, then Don't Save, as macOS orders them.
                    if ui
                        .add(PushButton::new("Save…").default_button().dialog())
                        .clicked()
                    {
                        answer = Some(Answer::Save);
                    }
                    if ui
                        .add(PushButton::new("Cancel").cancel_button().dialog())
                        .clicked()
                    {
                        answer = Some(Answer::Cancel);
                    }
                    if ui.add(PushButton::new("Don't Save").dialog()).clicked() {
                        answer = Some(Answer::DontSave);
                    }
                });
            },
        );
        if answer.is_none() && modal.close {
            answer = Some(Answer::Cancel);
        }
        let Some(answer) = answer else {
            return;
        };
        self.leaving = None;
        match answer {
            Answer::Save => self.save_annotations(ctx, Some(leave)),
            Answer::DontSave => self.go(ctx, leave),
            Answer::Cancel => {}
        }
    }

    /// Shows the notice, if there is one, until it is dismissed.
    fn notice_window(&mut self, ctx: &egui::Context) {
        let Some((title, text)) = &self.notice else {
            return;
        };
        let mut ok = false;
        let modal = theme::modal(ctx, egui::Id::unique("kymo notice"), title, 360.0, |ui| {
            ui.label(text.as_str());
            ui.add_space(8.0);
            theme::button_row(ui, |ui| {
                ok = ui
                    .add(PushButton::new("OK").default_button().dialog())
                    .clicked()
            });
        });
        if ok || modal.close {
            self.notice = None;
        }
    }

    /// Asks where to save the annotations and saves them there; then goes on to `then`, if
    /// the save succeeded.
    fn save_annotations(&mut self, ctx: &egui::Context, then: Option<Leave>) {
        if let Some(suggested) = self.viewer().map(Viewer::save_path) {
            self.ask(ctx, Dialog::Save(suggested, then));
        }
    }

    /// Saves the file's and the viewer's annotations to `path`, as an events table with
    /// the extension `.tsv` (so nothing reads it as another format, and the recording is
    /// never overwritten); whether it did. An error shows in a notice.
    pub fn save_annotations_to(&mut self, path: &Path) -> bool {
        let path = with_tsv(path);
        let State::Ready(viewer) = &mut self.state else {
            return false;
        };
        match write_file(&path, |out| viewer.write_annotations(out, false)) {
            Ok(()) => {
                viewer.mark_saved(path);
                true
            }
            Err(error) => {
                self.notice = Some((
                    "Could Not Save the Annotations".into(),
                    format!("{}: {error}", path.display()),
                ));
                false
            }
        }
    }

    /// Exports the annotations of the descriptions shown to `path`, as
    /// [`save_annotations_to`](Self::save_annotations_to) does, without marking them saved.
    pub fn export_shown_to(&mut self, path: &Path) -> bool {
        let path = with_tsv(path);
        let Some(viewer) = self.viewer() else {
            return false;
        };
        match write_file(&path, |out| viewer.write_annotations(out, true)) {
            Ok(()) => true,
            Err(error) => {
                self.notice = Some((
                    "Could Not Export the Annotations".into(),
                    format!("{}: {error}", path.display()),
                ));
                false
            }
        }
    }

    /// Adds the annotations of the file at `path` (an events table or MNE's CSV) as one
    /// step; whether it did. A notice tells of an error, and of annotations skipped.
    pub fn load_annotations_from(&mut self, path: &Path) -> bool {
        let State::Ready(viewer) = &mut self.state else {
            return false;
        };
        let name = file_name(path);
        let fail = |text: String| Some(("Could Not Load the Annotations".to_owned(), text));
        let Some(format) = Format::of(path) else {
            self.notice = fail(format!("{name} is not a .tsv or .csv file."));
            return false;
        };
        let context = annotation_file::Context::of(&viewer.document().recording);
        let read = File::open(path)
            .map_err(annotation_file::FileError::from)
            .and_then(|f| annotation_file::read(BufReader::new(f), format, &context));
        let loaded = match read {
            Ok(loaded) => loaded,
            Err(error) => {
                self.notice = fail(format!("{name}: {error}"));
                return false;
            }
        };
        let count = loaded.annotations.len();
        viewer.add_annotations(loaded.annotations);
        let mut skipped = Vec::new();
        if loaded.outside > 0 {
            skipped.push(format!("{} outside the recording", loaded.outside));
        }
        if loaded.unknown_channels > 0 {
            skipped.push(format!(
                "{} naming channels it doesn't have",
                loaded.unknown_channels
            ));
        }
        if !skipped.is_empty() || count == 0 {
            let mut text = format!("Loaded {count} annotation{} from {name}.", plural(count));
            if !skipped.is_empty() {
                text += &format!(" Skipped {}.", skipped.join(" and "));
            }
            self.notice = Some(("Annotations Loaded".into(), text));
        }
        true
    }

    /// Saves every channel's type and bad mark to `path` as a BIDS `channels.tsv` (with the
    /// extension `.tsv`, so the recording is never overwritten); whether it did. An error
    /// shows in a notice.
    pub fn save_channels_to(&mut self, path: &Path) -> bool {
        let path = with_tsv(path);
        let State::Ready(viewer) = &mut self.state else {
            return false;
        };
        match write_file(&path, |out| viewer.write_channels(out)) {
            Ok(()) => {
                viewer.set_channels_path(path);
                true
            }
            Err(error) => {
                self.notice = Some((
                    "Could Not Save the Channels".into(),
                    format!("{}: {error}", path.display()),
                ));
                false
            }
        }
    }

    /// Takes the channel types and bad marks of the `channels.tsv` at `path`; whether it
    /// did. A type kymo doesn't know, given to a channel, is kept as New Type… keeps one. A
    /// notice tells of an error, and of rows or types left out and units that differ.
    pub fn load_channels_from(&mut self, path: &Path) -> bool {
        let State::Ready(viewer) = &mut self.state else {
            return false;
        };
        let name = file_name(path);
        let context = channel_file::Context::of(&viewer.document().recording);
        let read = File::open(path)
            .map_err(annotation_file::FileError::from)
            .and_then(|f| channel_file::read(BufReader::new(f), &context));
        let loaded = match read {
            Ok(loaded) => loaded,
            Err(error) => {
                self.notice = Some((
                    "Could Not Load the Channels".into(),
                    format!("{name}: {error}"),
                ));
                return false;
            }
        };
        let refused = viewer.load_channels(&loaded);
        viewer.set_channels_path(path.to_owned());
        let mut kept = false;
        for (channel, kind) in &loaded.kinds {
            let custom = kind.known().is_none() && !kind.is_stim();
            let given = viewer.view().kind_of(*channel) == kind;
            let types = &mut self.options.settings.types;
            if custom && given && viewer.view().retyped(*channel) && !types.stored(kind) {
                types.insert(crate::types::TypeSet {
                    name: kind.name().to_owned(),
                    ..Default::default()
                });
                kept = true;
            }
        }
        if kept {
            viewer.set_type_settings(self.options.settings.types.clone());
        }
        let mut notes = Vec::new();
        if loaded.unknown > 0 {
            notes.push(format!(
                "Skipped {} row{} naming channels the recording doesn't have.",
                loaded.unknown,
                plural(loaded.unknown)
            ));
        }
        if refused > 0 {
            notes.push(format!(
                "Left {refused} channel{} as {}: only the file makes a channel Stim.",
                plural(refused),
                if refused == 1 { "it is" } else { "they are" }
            ));
        }
        if loaded.units_differ > 0 {
            let n = loaded.units_differ;
            notes.push(format!(
                "{n} channel{} {} other units in {name}; their values come from the \
                 recording.",
                plural(n),
                if n == 1 { "has" } else { "have" }
            ));
        }
        if loaded.kinds.is_empty() && loaded.bad.is_empty() {
            notes.insert(0, format!("{name} names none of the recording's channels."));
        }
        if !notes.is_empty() {
            self.notice = Some(("Channels Loaded".into(), notes.join(" ")));
        }
        true
    }

    fn current_path(&self) -> Option<&Path> {
        match &self.state {
            State::Empty => None,
            State::Loading(loading) => Some(loading.path()),
            State::Ready(viewer) => Some(&viewer.document().path),
            State::Failed { path, .. } => Some(path),
        }
    }

    fn poll_loading(&mut self) {
        let State::Loading(loading) = &self.state else {
            return;
        };
        let Some(result) = loading.poll() else {
            return;
        };
        // Recordings that open go first in Open Recent; ones that don't (moved, deleted,
        // not a recording) leave it.
        match &result {
            Ok(_) => self.options.recent.add(loading.path()),
            Err(_) => self.options.recent.remove(loading.path()),
        }
        self.state = match result {
            Ok((document, service)) => {
                if let Some(error) = service.sidecar_error()
                    && !std::mem::replace(&mut self.told_no_cache, true)
                {
                    let dir = self.options.sidecar_dir.as_deref();
                    self.notice = Some((
                        "Could Not Use the Disk Cache".to_owned(),
                        no_cache_text(dir, error),
                    ));
                }
                let mut viewer = Viewer::new(
                    document,
                    service,
                    self.options.settings.default_window_s,
                    self.options.settings.default_channels,
                    self.stim_options,
                );
                viewer.apply_settings(&self.options.settings);
                self.filters_on = false;
                State::Ready(Box::new(viewer))
            }
            Err(error) => State::Failed {
                path: loading.path().to_owned(),
                error: error_text(&error),
            },
        };
    }
}

impl eframe::App for KymoApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.frame(ui);
        self.show_file_dialog(&ui.ctx().clone(), frame);
    }

    /// Keeps the settings, the annotation colors, the recent recordings and the update
    /// checks' state for the next run.
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.options.settings.save(storage);
        self.options.update_state.save(storage);
        save_annotation_colors(&self.options.annotation_colors, storage);
        save_calibrations(&self.options.calibrations, storage);
        self.options.recent.save(storage);
    }

    fn on_exit(&mut self) {
        self.close_for_exit();
    }
}

/// What the notice says when a recording's overviews can't be cached in `dir`.
fn no_cache_text(dir: Option<&Path>, error: &SidecarError) -> String {
    let dir = dir.map_or_else(|| "the disk cache".into(), Path::to_string_lossy);
    // The file it names is a temporary one, which says nothing to the user.
    let reason = match error {
        SidecarError::Io { source, .. } => source.to_string(),
        error => error.to_string(),
    };
    format!(
        "Overviews can't be written to {dir} ({reason}). They are kept in memory instead \
         (about 10% of each recording) and are built again whenever a recording is opened."
    )
}

/// A file dialog's answer, once it comes.
type DialogFuture = Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>;

/// A file dialog, from when it is asked for until it answers.
enum FileDialog {
    /// Asked for during the frame, opened at its end.
    Asked(Dialog),
    /// On screen.
    Shown(Dialog, DialogFuture),
}

/// Wakes the UI for a file dialog's answer.
struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

/// What the menus show: whether a recording is open, what it has, and the toggles' states.
struct AppMenuState {
    ready: bool,
    /// Whether a file dialog is open, which leaves every action off until it answers.
    dialog: bool,
    /// Whether a window over the recording is active, for Close to close it.
    overlay: bool,
    /// Whether a text field has the keyboard, for Undo and Redo to act on.
    typing: bool,
    /// The labels of File → Open Recent.
    recent: Vec<String>,
    /// Whether annotation mode is on, and an annotation selected.
    editing: bool,
    selected: bool,
    /// Whether channels are selected in the channel list, for Esc to clear.
    channels_selected: bool,
    /// Whether any channel is bad, for Select Bad Channels.
    bad_channels: bool,
    /// Whether a drag is changing an annotation: until it ends, nothing else may, and Esc
    /// takes it back.
    dragging: bool,
    /// Whether a measurement is on screen or being made, for Esc to remove.
    measured: bool,
    can_undo: bool,
    can_redo: bool,
    sidebar: bool,
    menu_bar: bool,
    /// Whether the toolbar has its menu button, for Show Menu to open.
    menu_button: bool,
    status_bar: bool,
    scale_bars: bool,
    minimap: bool,
    clock_time: bool,
    paper_scale: bool,
    playback_speed: Speed,
    /// Whether there is more to play than the window shows.
    playable: bool,
    playing: bool,
    filters: bool,
    /// Whether the recording has a start time for Show Clock Time; true without one.
    start_time: bool,
    /// Whether the recording has stim channels, whose codes the rule annotates.
    stim: bool,
    /// Whether any annotations are shown, for Export Shown Annotations to write.
    shown: bool,
    /// Whether Merge Annotations has anything to merge.
    mergeable: bool,
    stim_options: EventOptions,
}

impl MenuState for AppMenuState {
    fn enabled(&self, action: Action) -> bool {
        if self.dialog {
            return false;
        }
        let now = match action {
            // Closes the active window, without a recording too.
            Action::Close if self.overlay => return true,
            // Selects a text field's text, without a recording too.
            Action::SelectAllChannels if self.typing => return true,
            Action::Undo => self.can_undo && !self.dragging || self.typing,
            Action::Redo => self.can_redo && !self.dragging || self.typing,
            Action::DeleteAnnotation => self.selected && !self.dragging,
            Action::MergeAnnotations => self.mergeable && !self.dragging,
            Action::Deselect => {
                self.selected || self.dragging || self.measured || self.channels_selected
            }
            Action::ExportShownAnnotations => self.shown,
            Action::ScaleSelectedUp | Action::ScaleSelectedDown | Action::DeselectChannels => {
                self.channels_selected
            }
            Action::SelectBadChannels => self.bad_channels,
            Action::ToggleClockTime => self.start_time,
            Action::TogglePlayback => self.playable,
            Action::ShowMenu => self.menu_button,
            Action::OpenRecent(index) => usize::from(index) < self.recent.len(),
            Action::ClearRecent => !self.recent.is_empty(),
            _ if action.stim_checked(self.stim_options).is_some() => self.stim,
            _ => true,
        };
        action.enabled(self.ready) && now
    }

    fn checked(&self, action: Action) -> Option<bool> {
        match action {
            Action::ToggleMenuBar => Some(self.menu_bar),
            Action::ToggleSidebar => Some(self.sidebar),
            Action::ToggleStatusBar => Some(self.status_bar),
            Action::ToggleScaleBars => Some(self.scale_bars),
            Action::ToggleMinimap => Some(self.minimap),
            // Off where it can't apply.
            Action::ToggleClockTime => Some(self.clock_time && self.start_time),
            Action::TogglePaperScale => Some(self.paper_scale),
            Action::PlaybackSpeed(speed) => Some(speed == self.playback_speed),
            Action::ToggleFilters => Some(self.filters),
            Action::ToggleEditing => Some(self.editing),
            _ => action.stim_checked(self.stim_options),
        }
    }

    fn label(&self, action: Action) -> Option<&'static str> {
        (action == Action::TogglePlayback).then_some(if self.playing { "Pause" } else { "Play" })
    }

    fn recent(&self) -> Vec<String> {
        self.recent.clone()
    }
}

/// The key press a text field takes as `action`, for Undo, Redo and Select All Channels:
/// ⌘Z, ⇧⌘Z and ⌘A.
pub fn text_field_key(action: Action) -> Option<Event> {
    let (key, shift) = match action {
        Action::Undo => (egui::Key::Z, false),
        Action::Redo => (egui::Key::Z, true),
        Action::SelectAllChannels => (egui::Key::A, false),
        _ => return None,
    };
    let mut modifiers = egui::Modifiers::COMMAND;
    modifiers.shift = shift;
    if cfg!(target_os = "macos") {
        modifiers.mac_cmd = true;
    } else {
        modifiers.ctrl = true;
    }
    Some(Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    })
}

/// Whether `path` is named as a BIDS `channels.tsv` (`…_channels.tsv`, in any case).
fn is_channels_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|n| n == "channels.tsv" || n.ends_with("_channels.tsv"))
}

/// `path` with the extension `.tsv`, unless it has it (in any case).
fn with_tsv(path: &Path) -> PathBuf {
    if Format::of(path) == Some(Format::Table) {
        path.to_owned()
    } else {
        let mut name = path.as_os_str().to_owned();
        name.push(".tsv");
        PathBuf::from(name)
    }
}

/// Where to suggest exporting the shown annotations, next to `saved`.
fn export_path(saved: &Path) -> PathBuf {
    let stem = saved
        .file_stem()
        .map_or("annotations".into(), |s| s.to_string_lossy());
    saved.with_file_name(format!("{stem}-shown.tsv"))
}

/// Starts the window and runs until it closes.
pub fn run(path: Option<PathBuf>) -> Result<()> {
    // macOS titles the app menu with the process name, which outside an app bundle is the
    // executable's ("kymo").
    #[cfg(target_os = "macos")]
    objc2_foundation::NSProcessInfo::processInfo()
        .setProcessName(objc2_foundation::ns_string!(APP_NAME));
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id("kymo")
            .with_icon(window_icon())
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size(MIN_WINDOW_SIZE)
            // macOS: the title bar unified with the header bar egui draws.
            .with_fullsize_content_view(cfg!(target_os = "macos"))
            .with_titlebar_shown(!cfg!(target_os = "macos"))
            .with_title_shown(!cfg!(target_os = "macos")),
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = crate::render::wgpu_setup();
    let inbox = Arc::new(Inbox::new());
    let receiving = inbox.clone();
    let creator: eframe::AppCreator<'static> = Box::new(move |cc| {
        let gpu = Gpu::new(cc.wgpu_render_state.as_ref());
        let options = Options {
            settings: Settings::load(cc.storage),
            annotation_colors: load_annotation_colors(cc.storage),
            calibrations: load_calibrations(cc.storage),
            recent: Recent::load(cc.storage),
            updates: Some(Source::github()),
            update_state: UpdateState::load(cc.storage),
            ..Options::default()
        };
        let native = options.menus == Menus::Native;
        let mut app = KymoApp::new(&cc.egui_ctx, gpu, options, path);
        app.follow_app_mode(AppMode::watch(&cc.egui_ctx));
        // Without it, egui draws the menu bar.
        if native {
            match NativeMenu::attach(cc) {
                Ok(menu) => app.set_native_menu(menu),
                Err(error) => eprintln!("kymo: no native menu bar: {error}"),
            }
        }
        if let Some(chrome) = Chrome::attach() {
            app.set_chrome(chrome);
        }
        app.receive_opened(&cc.egui_ctx, receiving);
        app.start(&cc.egui_ctx);
        Ok(Box::new(app))
    });
    run_window(options, creator, inbox)
}

/// Runs the window on eframe's own event loop: Windows and Linux hand over files only as
/// arguments.
#[cfg(not(target_os = "macos"))]
fn run_window(
    options: eframe::NativeOptions,
    creator: eframe::AppCreator<'static>,
    _inbox: Arc<Inbox>,
) -> Result<()> {
    eframe::run_native(APP_NAME, options, creator)
        .map_err(|e| anyhow::anyhow!("cannot open a window: {e}"))
}

/// Runs the window on an event loop built here, so that winit's app delegate can receive
/// the files Finder hands over (into `inbox`) before the app has launched: those it was
/// started for arrive before then.
#[cfg(target_os = "macos")]
fn run_window(
    options: eframe::NativeOptions,
    creator: eframe::AppCreator<'static>,
    inbox: Arc<Inbox>,
) -> Result<()> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event()
        .build()
        .map_err(|e| anyhow::anyhow!("cannot open a window: {e}"))?;
    crate::opened::receive_on(inbox);
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| anyhow::anyhow!("the window must be opened on the main thread"))?;
    // Winit's delegate, which it set while building the event loop.
    match NSApplication::sharedApplication(mtm).delegate() {
        Some(delegate) => {
            let delegate: &objc2::runtime::AnyObject = delegate.as_ref();
            crate::opened::add_open_urls(delegate.class());
        }
        None => eprintln!("kymo: no app delegate, files from Finder can't be opened"),
    }
    let mut app = eframe::create_native(APP_NAME, options, creator, &event_loop);
    event_loop
        .run_app(&mut app)
        .map_err(|e| anyhow::anyhow!("cannot open a window: {e}"))
}

/// Under System, whether the system's appearance is dark as AppKit tells it; `None` under
/// a forced theme, while the menus still force one, and off macOS. egui's system theme is
/// winit's report, which takes a theme forced on the menus for the system's and keeps it
/// after (see [`crate::app_mode::appkit_dark`]).
fn appkit_dark(theme: Theme) -> Option<bool> {
    #[cfg(target_os = "macos")]
    if theme == Theme::System {
        return crate::app_mode::appkit_dark();
    }
    let _ = theme;
    None
}
