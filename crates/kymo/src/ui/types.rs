//! What sets channel types' settings: in the sidebar a type's swatch, which sets its color,
//! and its menu ("⋯"), which sets its Remove Offset and scaling, and the Channel Types window,
//! which lists every type kymo knows, those set and the open recording's.

use eframe::egui::containers::menu::{MenuConfig, SubMenuButton};
use eframe::egui::{
    self, Align, Button, Checkbox, CursorIcon, Layout, Popup, PopupCloseBehavior, Response,
    RichText, Sense, TextEdit, Ui, Vec2,
};
use kymo_core::{ChannelKind, KNOWN_KINDS};

use crate::document::plural;

use crate::types::{TypeSet, TypeSettings};
use crate::ui::color::{Choice, picker, swatch, swatch_button};
use crate::ui::focus::{self, Ring};
use crate::ui::header::{LIST_GAP, disclosure, stripe, swatch_size};
use crate::ui::menus::check_item;
use crate::ui::palette::type_color;
use crate::ui::push_button::PushButton;
use crate::ui::readout::{format_sensitivity, sensitivity_unit};
use crate::ui::{Overlay, OverlayWindow, window_title};
use crate::view::{Snap, snap_sensitivity};

/// The window's title, and the button that opens it.
pub const CHANNEL_TYPES: &str = "Channel Types";

/// What opens the window from a type's popup.
pub const ALL_TYPES: &str = "All Types\u{2026}";

/// What opens a type's row of the Filters window from its popup.
pub const FILTER: &str = "Filter\u{2026}";

/// What a type's Remove Offset checkbox is named, for screen readers.
pub fn remove_offset_label(kind: &ChannelKind) -> String {
    format!("Remove Offset of {}", kind.name())
}

/// What a type's scaling checkbox is named, for screen readers.
pub fn own_scale_label(kind: &ChannelKind) -> String {
    format!("Scale Each {} Channel", kind.name())
}

/// A swatch of `size` in `kind`'s color, named "Color of {label}" for screen readers (`label`
/// names the row, as "EEG channels in Amp"): a click opens a color picker with Reset, as the
/// legend's swatches do. The type's other settings are in its [`type_menu`].
pub fn type_swatch(
    ui: &mut Ui,
    kind: &ChannelKind,
    label: &str,
    types: &mut TypeSettings,
    size: Vec2,
) {
    let color = type_color(kind, types, ui.visuals());
    let picked = types.color(kind).is_some();
    match swatch(ui, &format!("Color of {label}"), color, picked, size) {
        Some(Choice::Picked(c)) => types.set_color(kind, Some(c)),
        Some(Choice::Reset) => types.set_color(kind, None),
        None => {}
    }
}

/// How a "⋯" button's dots are drawn when the pointer isn't on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dots {
    /// Not at all (a channel's row, neither hovered nor selected).
    Hidden,
    Weak,
    /// In the text color: something in the menu differs from its start.
    Marked,
}

/// A square "⋯" button `height` high, named `label` for screen readers, with `hover` as its
/// tooltip, its dots drawn as `dots` says unless the pointer is on it or its menu is open
/// (then strong). The caller opens its menu.
pub fn dots_button(ui: &mut Ui, label: String, hover: String, dots: Dots, height: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(height), Sense::click());
    label_for(ui, &response, label);
    focus::ring(ui, &response, Ring::Rounded(3.0));
    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    let visuals = ui.visuals();
    let color = if response.hovered() || response.is_pointer_button_down_on() || open {
        Some(visuals.strong_text_color())
    } else {
        match dots {
            Dots::Hidden => None,
            Dots::Weak => Some(visuals.weak_text_color()),
            Dots::Marked => Some(visuals.text_color()),
        }
    };
    if response.hovered() || open {
        let fill = visuals.widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect.shrink(1.0), 3.0, fill);
    }
    if let Some(color) = color {
        let radius = (height / 14.0).max(1.0);
        for dx in [-1.0, 0.0, 1.0] {
            let center = rect.center() + Vec2::new(dx * radius * 3.2, 0.0);
            ui.painter().circle_filled(center, radius, color);
        }
    }
    response
        .on_hover_text(hover)
        .on_hover_cursor(CursorIcon::PointingHand)
}

/// Shows a menu's contents, `add_contents`, in a scroll area that doesn't scroll, as it
/// takes the scrolling a text field in it asks for to keep its cursor in view (New Type…,
/// Other Types). Otherwise the channel list the menu opens from would scroll: its button
/// out of view, the menu would close.
fn contained(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::neither()
        .id_salt("kymo menu")
        .show(ui, add_contents);
}

/// What a type's or a channel's menu asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuChoice {
    /// The Channel Types window.
    pub all_types: bool,
    /// A change of the channels' types.
    pub retype: Option<Retype>,
    /// The channels back to their type's amplitude (a channel's menu only).
    pub rejoin: bool,
    /// The channels marked bad (`true`) or good (a channel's menu only).
    pub bad: Option<bool>,
    /// The type's channels selected (a type's menu only).
    pub select: bool,
    /// The type's cutoffs, in the Filters window (a type's menu only).
    pub filter: bool,
}

/// A change of channels' types picked in a [`change_type_menu`].
#[derive(Clone, Debug, PartialEq)]
pub enum Retype {
    To(ChannelKind),
    /// Back to the types the file gives them.
    FromFile,
}

/// The channels a [`change_type_menu`] (or a [`channel_menu`]) changes, as it needs them.
pub struct Targets<'a> {
    /// Their types now.
    pub kinds: &'a [ChannelKind],
    /// The type the file gives them where they share one, else `None`.
    pub file_kind: Option<ChannelKind>,
    /// Whether any type differs from the file's.
    pub retyped: bool,
    /// Whether any was scaled on its own though its type shares an amplitude, for a
    /// channel menu's Scale With Type.
    pub scaled_alone: bool,
    /// How many are bad, for a channel menu's Mark as Bad and Mark as Good.
    pub bad: usize,
    /// Whether a high-pass filter removes the offset of them all, for a type menu's Remove
    /// Offset.
    pub high_passed: bool,
}

/// What the Change Type To menu is called, and its items.
pub const CHANGE_TYPE: &str = "Change Type To";
pub const OTHER_TYPES: &str = "Other Types";
pub const NEW_TYPE: &str = "New Type\u{2026}";
pub const FROM_FILE: &str = "From File";
/// The channel menu's item that returns channels scaled on their own to their type's
/// amplitude.
pub const SCALE_WITH_TYPE: &str = "Scale With Type";

/// The channel menu's item that marks `count` of a menu's `total` channels bad (or good):
/// "Mark as Bad" for a menu of one channel, else "Mark 3 Channels as Bad".
pub fn mark_label(count: usize, total: usize, bad: bool) -> String {
    let state = if bad { "Bad" } else { "Good" };
    match (total, count) {
        (1, _) => format!("Mark as {state}"),
        (_, 1) => format!("Mark 1 Channel as {state}"),
        _ => format!("Mark {count} Channels as {state}"),
    }
}

/// A Change Type To submenu for the channels `targets`: the recording's types (`recording`,
/// stim left out), checked where every target has it; Other Types, every other type kymo
/// knows or something was set for (stim left out), alphabetically, with a filter field
/// above; New Type…, a field to name one (a known spelling, as "EKG", is the known type;
/// stim can't be named); and From File, enabled while a type differs from the file's (with
/// the file's type where the targets share one). Naming a type kymo doesn't know keeps it
/// in `types`, so Other Types offers it from then on.
pub fn change_type_menu(
    ui: &mut Ui,
    targets: &Targets<'_>,
    recording: &[ChannelKind],
    types: &mut TypeSettings,
) -> Option<Retype> {
    let mut picked = None;
    ui.menu_button(CHANGE_TYPE, |ui| {
        picked = change_type_items(ui, targets, recording, types);
    });
    picked
}

/// The items of a [`change_type_menu`], in a menu that is open.
pub fn change_type_items(
    ui: &mut Ui,
    targets: &Targets<'_>,
    recording: &[ChannelKind],
    types: &mut TypeSettings,
) -> Option<Retype> {
    let mut picked = None;
    for kind in recording.iter().filter(|k| !k.is_stim()) {
        let all = targets.kinds.iter().all(|k| k == kind);
        if check_item(ui, true, all, true, kind.name(), None).clicked() && !all {
            picked = Some(Retype::To(kind.clone()));
        }
    }
    ui.separator();
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    SubMenuButton::new(OTHER_TYPES)
        .config(config.clone())
        .ui(ui, |ui| {
            if let Some(kind) = other_types(ui, recording, types) {
                picked = Some(Retype::To(kind));
                ui.close();
            }
        });
    SubMenuButton::new(NEW_TYPE).config(config).ui(ui, |ui| {
        if let Some(kind) = new_type(ui) {
            if kind.known().is_none() && !types.stored(&kind) {
                types.insert(TypeSet {
                    name: kind.name().to_owned(),
                    ..TypeSet::default()
                });
            }
            picked = Some(Retype::To(kind));
            ui.close();
        }
    });
    ui.separator();
    let text = match &targets.file_kind {
        Some(kind) => format!("{FROM_FILE} ({})", kind.name()),
        None => FROM_FILE.to_owned(),
    };
    if ui.add_enabled(targets.retyped, Button::new(text)).clicked() {
        picked = Some(Retype::FromFile);
    }
    picked
}

/// The Other Types submenu's contents: a filter field and the types it matches.
fn other_types(
    ui: &mut Ui,
    recording: &[ChannelKind],
    types: &TypeSettings,
) -> Option<ChannelKind> {
    let id = ui.scope_id().with("kymo other types filter");
    let mut filter: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let field = ui.add(
        TextEdit::singleline(&mut filter)
            .hint_text("Filter")
            .desired_width(OTHER_TYPES_WIDTH),
    );
    label_for(ui, &field, "Filter Other Types".to_owned());
    if !ui.memory(|m| m.focused().is_some()) {
        field.request_focus();
    }
    let others: Vec<ChannelKind> = listed_types(types, &[])
        .into_iter()
        .filter(|k| !k.is_stim() && !recording.contains(k) && matches(k, &filter))
        .collect();
    let mut picked = None;
    egui::ScrollArea::vertical()
        .max_height(ui.ctx().content_rect().height() * 0.4)
        .show(ui, |ui| {
            ui.set_min_width(OTHER_TYPES_WIDTH);
            if others.is_empty() {
                ui.label(RichText::new("No channel types match.").weak());
            }
            for kind in &others {
                if ui.button(kind.name()).clicked() {
                    picked = Some(kind.clone());
                }
            }
        });
    if picked.is_some() {
        filter.clear();
    }
    ui.data_mut(|d| d.insert_temp(id, filter));
    picked
}

/// The width of the Other Types and New Type… fields.
const OTHER_TYPES_WIDTH: f32 = 160.0;

/// The New Type… submenu's contents: a field to name the type, Enter or Change taking it,
/// and below what the name stands for (a known type spelled otherwise) or why it can't be
/// taken (empty, or stim).
fn new_type(ui: &mut Ui) -> Option<ChannelKind> {
    let id = ui.scope_id().with("kymo new type name");
    let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let field = ui.add(
        TextEdit::singleline(&mut name)
            .hint_text("Name")
            .desired_width(OTHER_TYPES_WIDTH),
    );
    label_for(ui, &field, "New Type Name".to_owned());
    if !ui.memory(|m| m.focused().is_some()) {
        field.request_focus();
    }
    let kind = ChannelKind::named(&name);
    let valid = !name.trim().is_empty() && !kind.is_stim();
    let note = if name.trim().is_empty() {
        String::new()
    } else if kind.is_stim() {
        "Stim channels come from the file.".to_owned()
    } else if kind.name() != name.trim() {
        format!("As {}", kind.name())
    } else {
        String::new()
    };
    if !note.is_empty() {
        ui.label(RichText::new(note).weak().small());
    }
    // The field gives up the keyboard on Enter, which `lost_focus` shows only a frame later.
    let entered =
        (field.has_focus() || field.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let change = ui.add_enabled(valid, PushButton::new("Change").default_button());
    let picked = (valid && (entered || change.clicked())).then_some(kind);
    if picked.is_some() {
        name.clear();
    }
    ui.data_mut(|d| d.insert_temp(id, name));
    picked
}

/// A "⋯" button `height` high at the end of a type's row, named "Options for {label}" for
/// screen readers: gray, or in the text color while `kind`'s Remove Offset or scaling
/// differs from its start. A click opens a menu (no title, as it opens at the type's row):
/// Remove Offset (checked and grayed out while a high-pass filter removes it) and Scale Each
/// Channel as checkable items and Filter… (none for stim channels), Select (its
/// `channels` channels, in the channel list), Change Type To (see [`change_type_menu`]; its
/// channels are `targets`), Reset, enabled while anything differs from the type's start (its
/// color too; a custom type keeps its entry), and All Types…, which asks for the Channel
/// Types window.
pub fn type_menu(
    ui: &mut Ui,
    kind: &ChannelKind,
    label: &str,
    types: &mut TypeSettings,
    (targets, recording): (&Targets<'_>, &[ChannelKind]),
    channels: usize,
    height: f32,
) -> MenuChoice {
    let name = kind.name();
    let dots = if types.options_changed(kind) {
        Dots::Marked
    } else {
        Dots::Weak
    };
    let response = dots_button(
        ui,
        format!("Options for {label}"),
        format!("Options for {name}"),
        dots,
        height,
    );
    let mut choice = MenuChoice::default();
    Popup::menu(&response).show(|ui| {
        contained(ui, |ui| {
            if !kind.is_stim() {
                let (remove_offset, own_scale) = (types.remove_offset(kind), types.own_scale(kind));
                let filtered = targets.high_passed;
                let on = remove_offset || filtered;
                let item = check_item(ui, !filtered, on, false, REMOVE_OFFSET, None)
                    .on_disabled_hover_text(HIGH_PASSED_TIP);
                label_for(ui, &item, remove_offset_label(kind));
                if item.clicked() {
                    types.set_remove_offset(kind, !remove_offset);
                }
                let item = check_item(ui, true, own_scale, false, OWN_SCALE, None);
                label_for(ui, &item, own_scale_label(kind));
                if item.clicked() {
                    types.set_own_scale(kind, !own_scale);
                }
                if ui.button(FILTER).clicked() {
                    choice.filter = true;
                }
                ui.separator();
            }
            let select = format!("Select {channels} {name} Channel{}", plural(channels));
            if ui.button(select).clicked() {
                choice.select = true;
            }
            ui.separator();
            choice.retype = change_type_menu(ui, targets, recording, types);
            ui.separator();
            let reset = ui.add_enabled(types.changed(kind), Button::new(format!("Reset {name}")));
            if reset.clicked() {
                types.reset(kind);
            }
            if ui.button(ALL_TYPES).clicked() {
                choice.all_types = true;
            }
        })
    });
    choice
}

/// A "⋯" button `height` high at the end of a channel's row, named "Options for {label}"
/// for screen readers, its dots drawn as `dots` says: a menu for that channel alone (what
/// acts on several is in the channel list's selection bar; no title, as it opens at the
/// channel's row), with Mark as Bad or Mark as Good, Change Type To (see
/// [`change_type_menu`]) and Scale With Type, enabled while it is scaled on its own.
pub fn channel_menu(
    ui: &mut Ui,
    label: &str,
    types: &mut TypeSettings,
    (targets, recording): (&Targets<'_>, &[ChannelKind]),
    dots: Dots,
    height: f32,
) -> MenuChoice {
    let response = dots_button(
        ui,
        format!("Options for {label}"),
        format!("Options for {label}"),
        dots,
        height,
    );
    let mut choice = MenuChoice::default();
    Popup::menu(&response).show(|ui| {
        choice = channel_menu_items(ui, types, (targets, recording));
    });
    choice
}

/// The items of a [`channel_menu`], in a menu that is open: also the menu a right-click on
/// a channel's name or trace opens.
pub fn channel_menu_items(
    ui: &mut Ui,
    types: &mut TypeSettings,
    (targets, recording): (&Targets<'_>, &[ChannelKind]),
) -> MenuChoice {
    let mut choice = MenuChoice::default();
    contained(ui, |ui| {
        let total = targets.kinds.len();
        for (count, bad) in [(total - targets.bad, true), (targets.bad, false)] {
            if count > 0 && ui.button(mark_label(count, total, bad)).clicked() {
                choice.bad = Some(bad);
            }
        }
        ui.separator();
        choice.retype = change_type_menu(ui, targets, recording, types);
        ui.separator();
        if ui
            .add_enabled(targets.scaled_alone, Button::new(SCALE_WITH_TYPE))
            .clicked()
        {
            choice.rejoin = true;
        }
    });
    choice
}

/// The checkboxes' text, also the window's column headers.
const REMOVE_OFFSET: &str = "Remove Offset";
const OWN_SCALE: &str = "Scale Each Channel";

/// The sensitivity column's header.
const PAPER_SCALE: &str = "Paper Scale";

/// What a type's Paper Scale field is named, for screen readers.
fn sensitivity_label(kind: &ChannelKind) -> String {
    format!("Paper Scale of {}", kind.name())
}

/// The Paper Scale field's width, in ems.
const SENSITIVITY_EMS: f32 = 4.0;

/// The widest unit a Paper Scale field has after it.
const WIDEST_UNIT: &str = "fT/cm per mm";

/// A type's Paper Scale sensitivity as a field, in the unit [`sensitivity_unit`] gives,
/// which follows it. What is typed applies when the field loses the focus (Return or a click
/// elsewhere): a positive number sets it, nothing returns it to the type's standard, and
/// anything else (or Esc) leaves it as it was. The up and down arrow keys step it through
/// the series Paper Scale scales through ([`SENSITIVITIES`]), from what is typed if that is
/// a positive number, and apply it at once.
///
/// [`SENSITIVITIES`]: crate::view::SENSITIVITIES
fn sensitivity_field(ui: &mut Ui, kind: &ChannelKind, types: &mut TypeSettings) {
    let (unit, per_si) = sensitivity_unit(kind);
    let id = ui.make_persistent_id(("paper scale", kind.key()));
    let field_id = id.with("field");
    let mut typed = ui.data_mut(|d| d.get_temp::<String>(id));
    // Arrow keys step while the field has focus, instead of moving its cursor.
    let steps = if ui.memory(|m| m.has_focus(field_id)) {
        ui.input_mut(|i| {
            i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i32
                - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i32
        })
    } else {
        0
    };
    let from = typed
        .as_deref()
        .and_then(parse_sensitivity)
        .or_else(|| types.sensitivity(kind).map(|s| s * per_si));
    if steps != 0
        && let Some(mut value) = from
    {
        let snap = if steps > 0 {
            Snap::Next
        } else {
            Snap::Previous
        };
        for _ in 0..steps.unsigned_abs() {
            value = snap_sensitivity(value, snap);
        }
        types.set_sensitivity(kind, Some(value / per_si));
        typed = Some(format_sensitivity(value));
        // Before the field has had focus for a frame, egui would also move focus with them.
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    let shown = types
        .sensitivity(kind)
        .map(|s| format_sensitivity(s * per_si))
        .unwrap_or_default();
    let mut text = typed.clone().unwrap_or_else(|| shown.clone());
    let em = egui::TextStyle::Body.resolve(ui.style()).size;
    let response = focus::control(ui, Ring::Edge, |ui| {
        ui.add(
            TextEdit::singleline(&mut text)
                .id(field_id)
                .desired_width(em * SENSITIVITY_EMS)
                .align(egui::Align2::RIGHT_CENTER),
        )
    });
    label_for(ui, &response, sensitivity_label(kind));
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        if response.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if text.trim().is_empty() {
                types.set_sensitivity(kind, None);
            } else if let Some(value) = parse_sensitivity(&text) {
                types.set_sensitivity(kind, Some(value / per_si));
            }
        }
        if typed.is_some() {
            ui.data_mut(|d| d.remove::<String>(id));
        }
    }
    ui.label(RichText::new(unit).weak());
}

/// A sensitivity typed in a Paper Scale field: a positive number, a comma counting as a
/// decimal point.
fn parse_sensitivity(text: &str) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// What the window marks types kymo doesn't know with, after their names.
const CUSTOM: &str = "Custom";

/// Names a widget for screen readers (and tests), whatever its text says.
pub(super) fn label_for(ui: &Ui, response: &egui::Response, label: String) {
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
}

/// The types the Channel Types window lists: every type kymo knows, every other type
/// something was set for, and the other types of the open recording (`recording`), each
/// once, by name in alphabetical order, ignoring case.
pub fn listed_types(types: &TypeSettings, recording: &[ChannelKind]) -> Vec<ChannelKind> {
    let mut listed: Vec<ChannelKind> = KNOWN_KINDS
        .iter()
        .map(|k| ChannelKind::named(k.name))
        .collect();
    let others = types
        .entries()
        .map(|t| ChannelKind::named(&t.name))
        .chain(recording.iter().cloned());
    for kind in others {
        if !listed.contains(&kind) {
            listed.push(kind);
        }
    }
    listed.sort_by_cached_key(|k| (k.name().to_lowercase(), k.name().to_owned()));
    listed
}

/// Whether `kind` matches the window's filter: its name or another of its spellings
/// contains `filter`, or "Custom" does for a type kymo doesn't know, as the window marks
/// it; ignoring case and surrounding spaces. Everything matches an empty filter.
pub fn matches(kind: &ChannelKind, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    if filter.is_empty() {
        return true;
    }
    let origin = if kind.known().is_some() { "" } else { CUSTOM };
    let aliases = kind.known().map_or(&[][..], |k| k.aliases);
    [kind.name(), kind.key(), origin]
        .into_iter()
        .chain(aliases.iter().copied())
        .any(|text| text.to_lowercase().contains(&filter))
}

/// The Channel Types window, while `open`: a filter field (`filter`), the column headers,
/// then a row per type of [`listed_types`] that matches it ([`matches`]): its swatch (a
/// click picks its color), its name, Remove Offset and Scale Each Channel (neither for stim
/// channels), its Paper Scale sensitivity, "Custom" grayed after a type kymo doesn't know,
/// and Reset for a type kymo knows while something differs from its start, Forget for
/// another type something was set for (which removes it from the list unless the recording
/// has it). The recording's types come first, in the sidebar's order, then the custom ones,
/// then the others folded under Other Types, alphabetically. The rows scroll beyond most
/// of the screen, under the headers. Remove Offset is checked and grayed out for the types
/// `high_passed`, whose offset a high-pass filter removes. Returns whether a setting
/// changed; the caller applies it at once.
pub fn channel_types_window(
    ctx: &egui::Context,
    open: &mut bool,
    types: &mut TypeSettings,
    (recording, high_passed): (&[ChannelKind], &[ChannelKind]),
    filter: &mut String,
) -> bool {
    let before = types.clone();
    // Listed and measured only while the window shows (see [`Overlay::shows`]).
    let shown = Overlay::ChannelTypes.shows(ctx, *open);
    let listed = if shown {
        listed_types(types, recording)
    } else {
        Vec::new()
    };
    let columns = if shown {
        Columns::of(ctx, &listed)
    } else {
        Columns::default()
    };
    // The types listed first, as the window opened, so that rows don't move while they
    // change: the recording's in its order, then custom ones.
    let first: Vec<String> = if shown {
        ctx.data_mut(|d| {
            d.get_temp_mut_or_insert_with(first_types_id(), || first_types(&listed, recording))
                .clone()
        })
    } else {
        ctx.data_mut(|d| d.remove_temp::<Vec<String>>(first_types_id()));
        Vec::new()
    };
    let matching: Vec<&ChannelKind> = listed.iter().filter(|k| matches(k, filter)).collect();
    let top: Vec<&ChannelKind> = first
        .iter()
        .filter_map(|key| matching.iter().copied().find(|k| k.key() == key))
        .collect();
    let others: Vec<&ChannelKind> = matching
        .iter()
        .copied()
        .filter(|k| !first.iter().any(|key| key == k.key()))
        .collect();
    let filtering = !filter.trim().is_empty();
    // The others folded under a row of their own while there are types above them; open
    // while filtering.
    let fold_id = egui::Id::unique("kymo other channel types open");
    let folds = !top.is_empty() && !others.is_empty();
    let unfolded = !folds || filtering || ctx.data(|d| d.get_temp(fold_id).unwrap_or(false));
    let rows = top.len() + usize::from(folds) + if unfolded { others.len() } else { 0 };
    let max_height = ctx.content_rect().height() * 0.6;
    let spacing = ctx.global_style().spacing.item_spacing.y;
    let scrolls = rows as f32 * (columns.row + spacing) - spacing + 2.0 * RING_ROOM > max_height;
    // Room beside the rows for the scroll bar while they scroll, which floats over it rather
    // than over the last column.
    let bar = if scrolls {
        let scroll = &ctx.global_style().spacing.scroll;
        scroll.bar_width + scroll.bar_inner_margin.max(scroll.bar_outer_margin)
    } else {
        0.0
    };
    let width = columns.total() + bar;
    Overlay::ChannelTypes.center_on_open(ctx, *open);
    egui::Window::new(window_title(ctx, Overlay::ChannelTypes, CHANNEL_TYPES))
        .resizable(false)
        // The window's width counts its frame too; set from the first frame, which egui
        // would lay out narrower, widening the window a frame later.
        .min_width(
            width
                + egui::Frame::window(&ctx.global_style())
                    .total_margin()
                    .sum()
                    .x,
        )
        .show_overlay(ctx, Overlay::ChannelTypes, open, |ui| {
            let field = focus::control(ui, Ring::Edge, |ui| {
                ui.add(
                    TextEdit::singleline(filter)
                        .hint_text("Filter")
                        .desired_width(width),
                )
            });
            label_for(ui, &field, "Filter Channel Types".to_owned());
            ui.add_space(6.0);
            if matching.is_empty() {
                ui.label(RichText::new("No channel types match.").weak());
                return;
            }
            // The rows as far below the headers as the rows are apart, the room for the
            // rings counting (egui adds the spacing after an item as it is allocated).
            ui.spacing_mut().item_spacing.y = (spacing - RING_ROOM).max(0.0);
            header_row(ui, &columns);
            let size = Vec2::new(columns.total(), columns.row);
            // At its full height from the first frame when it scrolls, rather than growing
            // into it over several, so the window opens centered.
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .min_scrolled_height(max_height)
                .auto_shrink([false, true])
                .content_margin(egui::Margin::symmetric(0, RING_ROOM as i8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = spacing;
                    let mut index = 0;
                    for &kind in &top {
                        table_row(ui, size, index, |ui| {
                            type_row(ui, kind, types, high_passed.contains(kind), &columns)
                        });
                        index += 1;
                    }
                    if folds {
                        table_row(ui, size, index, |ui| {
                            if fold_row(ui, unfolded, columns.row) && !filtering {
                                ui.data_mut(|d| d.insert_temp(fold_id, !unfolded));
                            }
                        });
                        index += 1;
                    }
                    if unfolded {
                        for &kind in &others {
                            table_row(ui, size, index, |ui| {
                                type_row(ui, kind, types, high_passed.contains(kind), &columns);
                            });
                            index += 1;
                        }
                    }
                });
        });
    *types != before
}

/// Room above the first row and below the last, inside the scroll area, which clips there:
/// the focus ring of a control in them reaches that far outside it.
pub(super) const RING_ROOM: f32 = focus::RING_WIDTH;

/// Where the window keeps which types it lists first while it is open.
fn first_types_id() -> egui::Id {
    egui::Id::unique("kymo channel types listed first")
}

/// The keys of the types of `listed` the window lists first: the recording's (`recording`),
/// in its order, as the sidebar lists them, then the other custom ones, as `listed` has
/// them.
fn first_types(listed: &[ChannelKind], recording: &[ChannelKind]) -> Vec<String> {
    let custom = listed
        .iter()
        .filter(|k| k.known().is_none() && !recording.contains(k));
    recording
        .iter()
        .chain(custom)
        .map(|k| k.key().to_owned())
        .collect()
}

/// Why Remove Offset is grayed out.
const HIGH_PASSED_TIP: &str = "The high-pass filter removes the offset.";

/// What the column headers explain when pointed at.
const REMOVE_OFFSET_TIP: &str = "Centers traces on their mean over the window and reads values \
     from it. Without it the mean is over the whole recording.";
const OWN_SCALE_TIP: &str = "Scales each channel on its own rather than all alike.";
const PAPER_SCALE_TIP: &str = "The sensitivity with Paper Scale on. \
     Values per mm are in the channels' own units. Empty returns to the standard.";
const TYPE_TIP: &str = "Click a color to change it.";

/// Space between the window's columns.
pub(super) const GAP: f32 = 12.0;

/// The widths of the window's columns, fitting every type listed, so they stay put as the
/// filter changes what shows, and its rows' height, as the sidebar's.
#[derive(Default)]
struct Columns {
    row: f32,
    name: f32,
    remove_offset: f32,
    own_scale: f32,
    paper: f32,
    button: f32,
}

impl Columns {
    fn of(ctx: &egui::Context, listed: &[ChannelKind]) -> Columns {
        let style = ctx.global_style();
        let font = egui::TextStyle::Body.resolve(&style);
        let width = |text: &str| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x
            })
        };
        // As [`swatch_size`] makes it.
        let swatch = ctx.fonts_mut(|f| f.row_height(&font)) * 0.7;
        // Custom types' names have the mark after them.
        let custom = LIST_GAP + width(CUSTOM);
        let names = listed
            .iter()
            .map(|k| width(k.name()) + if k.known().is_none() { custom } else { 0.0 })
            .fold(0.0, f32::max);
        let padding = 2.0 * style.spacing.button_padding.x;
        Columns {
            row: style.spacing.interact_size.y,
            name: (swatch + LIST_GAP + names).max(CHEVRON_ROOM + width(OTHER_TYPES)),
            remove_offset: width(REMOVE_OFFSET),
            own_scale: width(OWN_SCALE),
            paper: width(PAPER_SCALE).max(
                font.size * SENSITIVITY_EMS + style.spacing.item_spacing.x + width(WIDEST_UNIT),
            ),
            button: width("Reset").max(width("Forget")) + padding,
        }
    }

    fn total(&self) -> f32 {
        self.name + self.remove_offset + self.own_scale + self.paper + self.button + 4.0 * GAP
    }
}

/// What the Other Types row's chevron and the gap after it take, as the sidebar's.
const CHEVRON_ROOM: f32 = 10.0 + LIST_GAP;

/// A row of a window's table, `size` large (the table's width and a row high), striped as
/// the sidebar's rows are (every other one, from the second, by `index`), laid out left to right with the
/// columns' gaps. On whole pixels, as egui draws its controls, so that they are centered
/// in the row at any scale.
pub(super) fn table_row(ui: &mut Ui, size: Vec2, index: usize, add: impl FnOnce(&mut Ui)) {
    use egui::emath::GuiRounding;
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let rect = rect.round_to_pixels(ui.pixels_per_point());
    if index % 2 == 1 {
        stripe(ui, rect);
    }
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = GAP;
    add(&mut row);
}

/// A cell `width` wide and `height` high, its contents aligned so.
pub(super) fn fixed(
    ui: &mut Ui,
    (width, height): (f32, f32),
    align: Align,
    add: impl FnOnce(&mut Ui),
) {
    // A row's main alignment only applies when it justifies: centered as a column across
    // the cell, at its end from right to left.
    let layout = match align {
        Align::Min => Layout::left_to_right(Align::Center),
        Align::Center => Layout::top_down(Align::Center),
        Align::Max => Layout::right_to_left(Align::Center),
    };
    ui.allocate_ui_with_layout(Vec2::new(width, height), layout, |ui| {
        ui.set_min_width(width);
        add(ui);
    });
}

/// The window's column headers, each explaining its column when pointed at.
fn header_row(ui: &mut Ui, columns: &Columns) {
    let header = |text: &str| RichText::new(text).weak();
    // A line of text high, so that the headers' cells center them.
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(columns.total(), height), Sense::hover());
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let ui = &mut row;
    ui.spacing_mut().item_spacing.x = GAP;
    fixed(ui, (columns.name, height), Align::Min, |ui| {
        ui.label(header("Type")).on_hover_text(TYPE_TIP);
    });
    fixed(ui, (columns.remove_offset, height), Align::Center, |ui| {
        ui.label(header(REMOVE_OFFSET))
            .on_hover_text(REMOVE_OFFSET_TIP);
    });
    fixed(ui, (columns.own_scale, height), Align::Center, |ui| {
        ui.label(header(OWN_SCALE)).on_hover_text(OWN_SCALE_TIP);
    });
    fixed(ui, (columns.paper, height), Align::Min, |ui| {
        ui.label(header(PAPER_SCALE)).on_hover_text(PAPER_SCALE_TIP);
    });
}

/// The Other Types row: the sidebar's disclosure chevron, named "Expand Other Types" or
/// "Collapse Other Types", and the name, which also toggles. Returns whether it was clicked.
fn fold_row(ui: &mut Ui, open: bool, height: f32) -> bool {
    ui.spacing_mut().item_spacing.x = LIST_GAP;
    let arrow = disclosure(ui, open, OTHER_TYPES, height);
    let name = ui
        .add(egui::Label::new(OTHER_TYPES).sense(Sense::click()))
        .on_hover_cursor(CursorIcon::PointingHand);
    arrow.clicked() || name.clicked()
}

/// One type's row in the window.
fn type_row(
    ui: &mut Ui,
    kind: &ChannelKind,
    types: &mut TypeSettings,
    high_passed: bool,
    columns: &Columns,
) {
    let name = kind.name();
    fixed(ui, (columns.name, columns.row), Align::Min, |ui| {
        ui.spacing_mut().item_spacing.x = LIST_GAP;
        let color = type_color(kind, types, ui.visuals());
        let response = swatch_button(ui, &format!("Color of {name}"), color, swatch_size(ui));
        Popup::menu(&response)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                if let Some(c) = picker(ui, color) {
                    types.set_color(kind, Some(c));
                }
            });
        ui.label(name);
        if kind.known().is_none() {
            ui.label(RichText::new(CUSTOM).weak());
        }
    });
    if kind.is_stim() {
        ui.add_space(columns.remove_offset + columns.own_scale + columns.paper + 2.0 * GAP);
    } else {
        // Each checkbox centered under its header.
        let set = types.remove_offset(kind);
        let mut remove_offset = set || high_passed;
        let mut own_scale = types.own_scale(kind);
        for (flag, enabled, width, label) in [
            (
                &mut remove_offset,
                !high_passed,
                columns.remove_offset,
                remove_offset_label(kind),
            ),
            (
                &mut own_scale,
                true,
                columns.own_scale,
                own_scale_label(kind),
            ),
        ] {
            fixed(ui, (width, columns.row), Align::Center, |ui| {
                let response = focus::control(ui, Ring::Checkbox, |ui| {
                    ui.add_enabled(enabled, Checkbox::without_text(flag))
                })
                .on_disabled_hover_text(HIGH_PASSED_TIP);
                label_for(ui, &response, label);
            });
        }
        if !high_passed && remove_offset != set {
            types.set_remove_offset(kind, remove_offset);
        }
        if own_scale != types.own_scale(kind) {
            types.set_own_scale(kind, own_scale);
        }
        fixed(ui, (columns.paper, columns.row), Align::Min, |ui| {
            sensitivity_field(ui, kind, types);
        });
    }
    let known = kind.known().is_some();
    // At the row's end, so that Reset and Forget line up there.
    fixed(ui, (columns.button, columns.row), Align::Max, |ui| {
        if known && types.changed(kind) {
            let reset = ui.add(PushButton::new("Reset"));
            label_for(ui, &reset, format!("Reset {name}"));
            if reset.clicked() {
                types.reset(kind);
            }
        } else if !known && types.stored(kind) {
            let forget = ui.add(PushButton::new("Forget"));
            label_for(ui, &forget, format!("Forget {name}"));
            if forget.clicked() {
                types.forget(kind);
            }
        }
    });
}
