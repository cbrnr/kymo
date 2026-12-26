//! What the user can ask for: discrete actions (keys, menu items) and continuous gestures
//! (scrolling, pinching).

use kymo_core::stim::{EventOptions, EventRule};

use crate::keymap::Platform;
use crate::playback::Speed;

/// A command from a key or a menu item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    Open,
    /// Opens the recording at this index in File → Open Recent (see [`crate::recent`]).
    OpenRecent(u8),
    /// Empties File → Open Recent.
    ClearRecent,
    Close,
    Quit,
    /// Adds the annotations of a file (an events table or MNE's CSV).
    LoadAnnotations,
    /// Saves the file's and the viewer's annotations as an events table.
    SaveAnnotations,
    /// Saves the annotations of the descriptions shown, stim ones included.
    ExportShownAnnotations,
    /// Takes channel types and bad channels from a BIDS `channels.tsv`.
    LoadChannels,
    /// Saves channel types and bad channels as a BIDS `channels.tsv`.
    SaveChannels,
    /// Shows or hides the Recording Info window: everything `--info` prints.
    RecordingInfo,
    Settings,
    Shortcuts,
    /// An About window; macOS uses the system's About panel instead.
    About,
    /// Asks GitHub for the latest release and tells whether it is newer (see
    /// [`crate::update`]).
    CheckForUpdates,
    /// A quarter window back or forward in time.
    PanLeft,
    PanRight,
    /// A whole window back or forward.
    PageLeft,
    PageRight,
    ToStart,
    ToEnd,
    /// Asks for a time and moves the window to start there.
    GoToTime,
    /// Lets the window move through the recording by itself, or stops it (see
    /// [`crate::playback`]).
    TogglePlayback,
    /// Plays this fast, now or from the next time on (a setting, real time by default).
    PlaybackSpeed(Speed),
    ZoomIn,
    ZoomOut,
    /// 20 s from the current start.
    DefaultWindow,
    /// The whole recording.
    Fit,
    ChannelUp,
    ChannelDown,
    ChannelPageUp,
    ChannelPageDown,
    FirstChannels,
    LastChannels,
    MoreChannels,
    FewerChannels,
    /// Taller traces: a smaller amplitude per channel spacing.
    ScaleUp,
    ScaleDown,
    /// Taller traces for the selected channels alone (see
    /// [`crate::view::ViewState::scale_channels`]).
    ScaleSelectedUp,
    ScaleSelectedDown,
    /// Fits each channel type's amplitude to what the window shows (see [`crate::scale`]),
    /// once the window is complete.
    AutoScale,
    /// The amplitudes a recording opens with, per type.
    DefaultScale,
    /// Shows or hides the menu bar on Windows and Linux (a setting, off by default); while
    /// it is hidden, the toolbar's menu button holds its menus.
    ToggleMenuBar,
    /// Opens the toolbar's menu button's menu, while the menu bar is hidden (Windows and
    /// Linux).
    ShowMenu,
    /// Shows or hides the sidebar (file header and channel list).
    ToggleSidebar,
    /// Shows or hides the status line below the traces (a setting, on by default).
    ToggleStatusBar,
    /// Shows or hides the scale bars beside the traces (a setting, on by default).
    ToggleScaleBars,
    /// Shows or hides the minimap below the traces, in place of the time scrollbar (a
    /// setting, off by default).
    ToggleMinimap,
    /// Writes times as times of day from the recording's start time instead of from the
    /// start (a setting, off by default); grayed out for recordings without a start time.
    ToggleClockTime,
    /// Fixes amplitudes per millimeter on screen and time as a paper speed in mm/s, as on
    /// paper (a setting, off by default; see [`crate::view::ViewState::set_paper_scale`]).
    TogglePaperScale,
    /// Shows the channels filtered with their types' cutoffs, or as recorded (off for a
    /// recording just opened); opens the Filters window instead while no channel would be
    /// filtered.
    ToggleFilters,
    /// Opens the Filters window: the cutoffs of the recording's channel types.
    Filters,
    /// Stim events at every change to a non-zero code (see [`EventRule`]).
    StimEveryChange,
    /// Stim annotations only at changes from 0.
    StimFromZero,
    /// Stim annotations only at changes to a larger code.
    StimIncreasing,
    /// Whether a code at a stim channel's first sample is annotated.
    ToggleInitialCode,
    /// Turns annotation mode on or off: dragging in the traces creates annotations
    /// instead of panning, and clicking selects them.
    ToggleEditing,
    /// Undoes the last annotation edit, or the last typing in a text field with the
    /// keyboard.
    Undo,
    Redo,
    /// Removes the selected annotation.
    DeleteAnnotation,
    /// Merges the shown annotations of a kind that overlap or touch.
    MergeAnnotations,
    /// Clears the annotation selection.
    Deselect,
    /// Selects every channel in the channel list; a text field with the keyboard selects
    /// its text instead.
    SelectAllChannels,
    SelectBadChannels,
    DeselectChannels,
}

impl Action {
    pub const ALL: [Action; 70] = [
        Action::Open,
        Action::OpenRecent(0),
        Action::ClearRecent,
        Action::Close,
        Action::Quit,
        Action::LoadAnnotations,
        Action::SaveAnnotations,
        Action::ExportShownAnnotations,
        Action::LoadChannels,
        Action::SaveChannels,
        Action::RecordingInfo,
        Action::Settings,
        Action::Shortcuts,
        Action::About,
        Action::CheckForUpdates,
        Action::PanLeft,
        Action::PanRight,
        Action::PageLeft,
        Action::PageRight,
        Action::ToStart,
        Action::ToEnd,
        Action::GoToTime,
        Action::TogglePlayback,
        Action::PlaybackSpeed(Speed::X1),
        Action::PlaybackSpeed(Speed::X2),
        Action::PlaybackSpeed(Speed::X5),
        Action::PlaybackSpeed(Speed::X10),
        Action::PlaybackSpeed(Speed::X20),
        Action::PlaybackSpeed(Speed::X50),
        Action::ZoomIn,
        Action::ZoomOut,
        Action::DefaultWindow,
        Action::Fit,
        Action::ChannelUp,
        Action::ChannelDown,
        Action::ChannelPageUp,
        Action::ChannelPageDown,
        Action::FirstChannels,
        Action::LastChannels,
        Action::MoreChannels,
        Action::FewerChannels,
        Action::ScaleUp,
        Action::ScaleDown,
        Action::ScaleSelectedUp,
        Action::ScaleSelectedDown,
        Action::AutoScale,
        Action::DefaultScale,
        Action::ToggleMenuBar,
        Action::ShowMenu,
        Action::ToggleSidebar,
        Action::ToggleStatusBar,
        Action::ToggleScaleBars,
        Action::ToggleMinimap,
        Action::ToggleClockTime,
        Action::TogglePaperScale,
        Action::ToggleFilters,
        Action::Filters,
        Action::StimEveryChange,
        Action::StimFromZero,
        Action::StimIncreasing,
        Action::ToggleInitialCode,
        Action::ToggleEditing,
        Action::Undo,
        Action::Redo,
        Action::DeleteAnnotation,
        Action::MergeAnnotations,
        Action::Deselect,
        Action::SelectAllChannels,
        Action::SelectBadChannels,
        Action::DeselectChannels,
    ];

    /// The name in menus and the shortcut overview.
    pub fn label(self) -> &'static str {
        match self {
            Action::Open => "Open…",
            // Menus show the recording's name instead.
            Action::OpenRecent(_) => "Open Recent",
            Action::ClearRecent => "Clear Menu",
            Action::Close => "Close",
            Action::Quit => "Quit",
            Action::LoadAnnotations => "Load Annotations…",
            Action::SaveAnnotations => "Save Annotations…",
            Action::ExportShownAnnotations => "Export Shown Annotations…",
            Action::LoadChannels => "Load Channels…",
            Action::SaveChannels => "Save Channels…",
            Action::RecordingInfo => "Recording Info…",
            Action::Settings => "Settings…",
            Action::Shortcuts => "Keyboard Shortcuts",
            Action::About => "About Kymo",
            Action::CheckForUpdates => "Check for Updates…",
            Action::PanLeft => "Back a Quarter Window",
            Action::PanRight => "Forward a Quarter Window",
            Action::PageLeft => "Back a Window",
            Action::PageRight => "Forward a Window",
            Action::ToStart => "Start of Recording",
            Action::ToEnd => "End of Recording",
            Action::GoToTime => "Go to Time…",
            Action::TogglePlayback => "Play / Pause",
            Action::PlaybackSpeed(speed) => speed.label(),
            Action::ZoomIn => "Zoom In",
            Action::ZoomOut => "Zoom Out",
            Action::DefaultWindow => "Default Window",
            Action::Fit => "Fit Recording",
            Action::ChannelUp => "Channel Up",
            Action::ChannelDown => "Channel Down",
            Action::ChannelPageUp => "Page of Channels Up",
            Action::ChannelPageDown => "Page of Channels Down",
            Action::FirstChannels => "First Channels",
            Action::LastChannels => "Last Channels",
            Action::MoreChannels => "More Channels",
            Action::FewerChannels => "Fewer Channels",
            Action::ScaleUp => "Scale Up",
            Action::ScaleDown => "Scale Down",
            Action::ScaleSelectedUp => "Scale Selected Channels Up",
            Action::ScaleSelectedDown => "Scale Selected Channels Down",
            Action::AutoScale => "Auto Scale",
            Action::DefaultScale => "Default Scale",
            Action::ToggleMenuBar => "Show Menu Bar",
            Action::ShowMenu => "Show Menu",
            Action::ToggleSidebar => "Show Sidebar",
            Action::ToggleStatusBar => "Show Status Bar",
            Action::ToggleScaleBars => "Show Scale Bars",
            Action::ToggleMinimap => "Show Minimap",
            Action::ToggleClockTime => "Show Clock Time",
            Action::TogglePaperScale => "Paper Scale",
            Action::ToggleFilters => "Apply Filters",
            Action::Filters => "Filters…",
            Action::StimEveryChange => "Every Change",
            Action::StimFromZero => "From Zero",
            Action::StimIncreasing => "Increasing",
            Action::ToggleInitialCode => "Initial Code",
            Action::ToggleEditing => "Edit Annotations",
            Action::Undo => "Undo",
            Action::Redo => "Redo",
            Action::DeleteAnnotation => "Delete",
            Action::MergeAnnotations => "Merge Annotations",
            Action::Deselect => "Deselect",
            Action::SelectAllChannels => "Select All Channels",
            Action::SelectBadChannels => "Select Bad Channels",
            Action::DeselectChannels => "Deselect All Channels",
        }
    }

    /// Whether menus show the action with a checkmark when it is on.
    pub fn checkable(self) -> bool {
        matches!(
            self,
            Action::ToggleMenuBar
                | Action::ToggleSidebar
                | Action::ToggleStatusBar
                | Action::ToggleScaleBars
                | Action::ToggleMinimap
                | Action::ToggleClockTime
                | Action::TogglePaperScale
                | Action::ToggleFilters
                | Action::PlaybackSpeed(_)
                | Action::StimEveryChange
                | Action::StimFromZero
                | Action::StimIncreasing
                | Action::ToggleInitialCode
                | Action::ToggleEditing
        )
    }

    /// Whether the checkable action is one choice of several that exclude each other (the
    /// playback speeds, the stim annotation rules), shown with a radio button in the egui menus. Native menus
    /// keep the checkmark: macOS marks such choices that way too, and muda has no radio
    /// items for Windows.
    pub fn radio(self) -> bool {
        matches!(
            self,
            Action::PlaybackSpeed(_)
                | Action::StimEveryChange
                | Action::StimFromZero
                | Action::StimIncreasing
        )
    }

    /// The stim annotation options after this action, if it is one of the Stim Annotations
    /// items.
    pub fn stim_options(self, options: EventOptions) -> Option<EventOptions> {
        let rule = |rule| EventOptions { rule, ..options };
        match self {
            Action::StimEveryChange => Some(rule(EventRule::EveryChange)),
            Action::StimFromZero => Some(rule(EventRule::FromZero)),
            Action::StimIncreasing => Some(rule(EventRule::Increasing)),
            Action::ToggleInitialCode => Some(EventOptions {
                initial_event: !options.initial_event,
                ..options
            }),
            _ => None,
        }
    }

    /// Whether the action is on under the stim annotation `options`, if it is one of their
    /// items.
    pub fn stim_checked(self, options: EventOptions) -> Option<bool> {
        match self {
            Action::StimEveryChange => Some(options.rule == EventRule::EveryChange),
            Action::StimFromZero => Some(options.rule == EventRule::FromZero),
            Action::StimIncreasing => Some(options.rule == EventRule::Increasing),
            Action::ToggleInitialCode => Some(options.initial_event),
            _ => None,
        }
    }

    /// Whether the action needs an open recording; menu items for it are grayed out
    /// without one.
    pub fn needs_recording(self) -> bool {
        !matches!(
            self,
            Action::Open
                | Action::OpenRecent(_)
                | Action::ClearRecent
                | Action::Quit
                | Action::Settings
                | Action::Shortcuts
                | Action::About
                | Action::CheckForUpdates
                | Action::ToggleMenuBar
                | Action::ShowMenu
                | Action::ToggleStatusBar
                | Action::ToggleScaleBars
                | Action::ToggleMinimap
                | Action::ToggleClockTime
                | Action::TogglePaperScale
                | Action::PlaybackSpeed(_)
        )
    }

    pub fn enabled(self, has_recording: bool) -> bool {
        has_recording || !self.needs_recording()
    }

    /// Whether the action exists on `platform`: the menu bar can't be hidden on macOS,
    /// where it is the system's, at the screen's top.
    pub fn available(self, platform: Platform) -> bool {
        platform != Platform::Mac || !matches!(self, Action::ToggleMenuBar | Action::ShowMenu)
    }
}

/// A continuous input, already in the view's terms. Distances are in points (logical
/// pixels) and follow the content: positive moves it right or down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// Moves the traces right by `points`, showing earlier times.
    Pan { points: f64 },
    /// Moves the channel rows down by `points`, showing earlier channels.
    ScrollRows { points: f64 },
    /// Magnifies time by `factor` (above 1 zooms in) around the pointer.
    Zoom { factor: f64 },
    /// Makes traces `factor` times taller.
    Scale { factor: f64 },
    /// Shows `factor` times fewer rows (above 1 magnifies them).
    Rows { factor: f64 },
    /// Makes the trace under the pointer `factor` times taller, or the selected channels'
    /// where it is one of them.
    ScaleChannel { factor: f64 },
}
