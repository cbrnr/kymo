//! The Filters window: the cutoffs the recording's channel types are filtered with, and
//! whether they are applied.

use std::collections::HashMap;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Align, Checkbox, Key, Label, Modifiers, RichText, TextEdit, Ui, Vec2};
use kymo_core::filter::Band;
use kymo_core::{ChannelKind, Recording};

use crate::action::Action;
use crate::filters::{self, HIGHEST_CUTOFF, Side, TypeFilters, cutoff_text};
use crate::types::TypeSettings;
use crate::ui::focus::{self, Ring};
use crate::ui::header::{LIST_GAP, swatch_size};
use crate::ui::palette::type_color;
use crate::ui::push_button::PushButton;
use crate::ui::types::{GAP, RING_ROOM, fixed, label_for, table_row};
use crate::ui::{Overlay, OverlayWindow, hint_text, window_title};
use crate::view::ViewState;

/// The window's title.
pub const FILTERS: &str = "Filters";

/// Why a type's cutoffs are grayed out.
const IRREGULAR_TIP: &str = "These channels have irregular time stamps and can't be filtered.";

/// A channel type of the recording and what its cutoffs can be.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeRates {
    pub kind: ChannelKind,
    /// The sampling rates of its channels, rising; not those on irregular time stamps, which
    /// can't be filtered.
    pub rates: Vec<f64>,
}

/// The channel types of `recording` that could be filtered, in the sidebar's order: all but
/// stim.
pub fn types_of(recording: &Recording, view: &ViewState) -> Vec<TypeRates> {
    let mut types: Vec<TypeRates> = view
        .kinds()
        .into_iter()
        .filter(|kind| !kind.is_stim())
        .map(|kind| TypeRates {
            kind,
            rates: Vec::new(),
        })
        .collect();
    for &c in view.order() {
        let grid = recording.grid(recording.channel(c).grid);
        if grid.times().is_none()
            && let Some(t) = types.iter_mut().find(|t| t.kind == *view.kind_of(c))
            && !t.rates.contains(&grid.rate())
        {
            t.rates.push(grid.rate());
        }
    }
    for t in &mut types {
        t.rates.sort_by(f64::total_cmp);
    }
    types
}

/// What is typed in the window's fields, and where the keyboard goes.
#[derive(Clone, Debug, Default)]
pub struct Fields {
    /// What a field holds that isn't applied: being typed, or refused.
    typed: HashMap<(ChannelKind, Side), String>,
    /// The type whose first field gets the keyboard once it shows.
    focus: Option<ChannelKind>,
}

impl Fields {
    /// Gives `kind`'s first field the keyboard once the window shows it.
    pub fn focus(&mut self, kind: ChannelKind) {
        self.focus = Some(kind);
    }

    /// The cutoff typed in a field, if it holds one.
    fn cutoff(&self, kind: &ChannelKind, side: Side) -> Option<Option<f64>> {
        parse(self.typed.get(&(kind.clone(), side))?)
    }

    /// Applies what is typed in a field, with what the type's other field was refused where
    /// the two go together. What can't be read is dropped, what can't be set stays.
    fn apply(&mut self, kind: &ChannelKind, side: Side, filters: &mut TypeFilters) {
        let key = (kind.clone(), side);
        let Some(text) = self.typed.get(&key) else {
            return;
        };
        let Some(cutoff) = parse(text) else {
            self.typed.remove(&key);
            return;
        };
        let other = match side {
            Side::High => Side::Low,
            Side::Low => Side::High,
        };
        let both = self.cutoff(kind, other).and_then(|refused| {
            let (high, low) = match side {
                Side::High => (cutoff, refused),
                Side::Low => (refused, cutoff),
            };
            filters::band(high, low).ok()
        });
        let alone = filters::with(filters.band(kind), side, cutoff);
        if let Some(band) = both {
            filters.set(kind, band);
            self.forget(kind);
        } else if let Ok(band) = alone {
            filters.set(kind, band);
            self.typed.remove(&key);
        }
    }

    /// Drops what `kind`'s fields hold.
    fn forget(&mut self, kind: &ChannelKind) {
        self.typed.retain(|(k, _), _| k != kind);
    }
}

/// A cutoff as typed: a number of Hz, a comma counting as a decimal point, or none when it is
/// empty or "Off". `None` for anything else.
fn parse(text: &str) -> Option<Option<f64>> {
    let text = text.trim().to_lowercase().replace(',', ".");
    if text.is_empty() || text == "off" {
        return Some(None);
    }
    let number = text.strip_suffix("hz").unwrap_or(&text).trim_end();
    let cutoff = number.parse::<f64>().ok()?;
    (cutoff.is_finite() && cutoff <= HIGHEST_CUTOFF).then_some(Some(cutoff))
}

/// The Filters window, while `open`: Apply Filters (`on`), then a row per type of the
/// recording (`recording`, see [`types_of`]): its color and name, its cutoffs as fields (see
/// [`cutoff_field`]) and Reset, while they differ from those it starts with. A type without
/// evenly sampled channels is grayed out. Below, why a cutoff was refused, and which ones
/// don't apply at the channels' sampling rates. Changes `on` and `filters`, which the caller
/// applies at once.
pub fn filters_window(
    ctx: &egui::Context,
    open: &mut bool,
    on: &mut bool,
    filters: &mut TypeFilters,
    types: &TypeSettings,
    recording: &[TypeRates],
    fields: &mut Fields,
) {
    if !*open {
        *fields = Fields::default();
    }
    // Measured only while the window shows (see [`Overlay::shows`]).
    let columns = if Overlay::Filters.shows(ctx, *open) {
        Columns::of(ctx, recording)
    } else {
        Columns::default()
    };
    let max_height = ctx.content_rect().height() * 0.6;
    Overlay::Filters.center_on_open(ctx, *open);
    let margin = egui::Frame::window(&ctx.global_style())
        .total_margin()
        .sum()
        .x;
    egui::Window::new(window_title(ctx, Overlay::Filters, FILTERS))
        .resizable(false)
        .default_width(columns.total() + margin)
        .min_width(columns.total() + margin)
        .max_width(columns.total() + margin)
        .show_overlay(ctx, Overlay::Filters, open, |ui| {
            ui.set_width(columns.total());
            focus::control(ui, Ring::Checkbox, |ui| {
                ui.add(Checkbox::new(on, Action::ToggleFilters.label()))
            });
            ui.add_space(6.0);
            if recording.is_empty() {
                ui.label(RichText::new("No channels to filter.").weak());
                return;
            }
            let spacing = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = (spacing - RING_ROOM).max(0.0);
            header_row(ui, &columns);
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .auto_shrink([false, true])
                .content_margin(egui::Margin::symmetric(0, RING_ROOM as i8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = spacing;
                    let size = Vec2::new(columns.total(), columns.row);
                    for (index, of) in recording.iter().enumerate() {
                        table_row(ui, size, index, |ui| {
                            type_row(ui, of, filters, types, fields, &columns);
                        });
                    }
                });
            ui.spacing_mut().item_spacing.y = spacing;
            let error = ui.visuals().error_fg_color;
            let refused = recording
                .iter()
                .filter_map(|of| refused_text(ui, &of.kind, filters, fields))
                .map(|text| hint_text(&text).color(error));
            let skipped = recording
                .iter()
                .flat_map(|of| skipped_texts(of, filters))
                .map(|text| hint_text(&text).weak());
            for (i, text) in refused
                .chain(skipped)
                .collect::<Vec<_>>()
                .into_iter()
                .enumerate()
            {
                if i == 0 {
                    ui.add_space(4.0);
                }
                ui.add(Label::new(text).wrap());
            }
        });
}

/// Why a cutoff typed for `kind` isn't in effect, once its field has lost the keyboard.
fn refused_text(
    ui: &Ui,
    kind: &ChannelKind,
    filters: &TypeFilters,
    fields: &Fields,
) -> Option<String> {
    Side::BOTH.into_iter().find_map(|side| {
        if ui.memory(|m| m.has_focus(field_id(kind, side))) {
            return None;
        }
        let cutoff = fields.cutoff(kind, side)?;
        let refused = filters::with(filters.band(kind), side, cutoff).err()?;
        Some(format!("{}: {}", kind.name(), refused.text()))
    })
}

/// The cutoffs of a type that aren't applied, to some or any of its channels, as they aren't
/// below half the sampling rate.
fn skipped_texts(of: &TypeRates, filters: &TypeFilters) -> Vec<String> {
    let name = of.kind.name();
    let band = filters.band(&of.kind);
    Side::BOTH
        .into_iter()
        .filter_map(|side| {
            let cutoff = side.of(band)?;
            let skipped = |rate: f64| side.of(band.at_rate(rate)).is_none();
            let highest = of.rates.iter().rev().find(|&&rate| skipped(rate))?;
            let cutoff = cutoff_text(cutoff);
            Some(if of.rates.last() == Some(highest) {
                format!(
                    "{name}: {cutoff} Hz is not applied because it is not below half the \
                     sampling rate."
                )
            } else {
                let rate = cutoff_text(*highest);
                format!(
                    "{name}: {cutoff} Hz is not applied to channels sampled at {rate} Hz or less."
                )
            })
        })
        .collect()
}

/// A cutoff field's width, in ems.
const FIELD_EMS: f32 = 4.0;

const UNIT: &str = "Hz";

/// The widths of the window's columns and its rows' height, as the Channel Types window's.
#[derive(Default)]
struct Columns {
    row: f32,
    name: f32,
    cutoff: f32,
    button: f32,
}

impl Columns {
    fn of(ctx: &egui::Context, recording: &[TypeRates]) -> Columns {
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
        let names = recording
            .iter()
            .map(|of| width(of.kind.name()))
            .fold(0.0, f32::max);
        let field = font.size * FIELD_EMS + style.spacing.item_spacing.x + width(UNIT);
        Columns {
            row: style.spacing.interact_size.y,
            // At least as wide as a usual type's name, so that the window's title fits.
            name: swatch + LIST_GAP + names.max(font.size * 6.0),
            cutoff: field.max(width(Side::High.name())),
            button: width("Reset") + 2.0 * style.spacing.button_padding.x,
        }
    }

    fn total(&self) -> f32 {
        self.name + 2.0 * self.cutoff + self.button + 3.0 * GAP
    }
}

/// What the column headers explain when pointed at.
fn header_tip(side: Side) -> &'static str {
    match side {
        Side::High => {
            "Removes what is slower than this, such as drifts and the offset. Empty turns it off."
        }
        Side::Low => {
            "Removes what is faster than this, such as line noise and muscle activity. Empty \
             turns it off."
        }
    }
}

/// The window's column headers.
fn header_row(ui: &mut Ui, columns: &Columns) {
    let height = ui.text_style_height(&egui::TextStyle::Body);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        fixed(ui, (columns.name, height), Align::Min, |ui| {
            ui.label(RichText::new("Type").weak());
        });
        for side in Side::BOTH {
            fixed(ui, (columns.cutoff, height), Align::Min, |ui| {
                ui.label(RichText::new(side.name()).weak())
                    .on_hover_text(header_tip(side));
            });
        }
    });
}

/// One type's row.
fn type_row(
    ui: &mut Ui,
    of: &TypeRates,
    filters: &mut TypeFilters,
    types: &TypeSettings,
    fields: &mut Fields,
    columns: &Columns,
) {
    let kind = &of.kind;
    let name = kind.name();
    let enabled = !of.rates.is_empty();
    fixed(ui, (columns.name, columns.row), Align::Min, |ui| {
        ui.spacing_mut().item_spacing.x = LIST_GAP;
        let color = type_color(kind, types, ui.visuals());
        let (rect, _) = ui.allocate_exact_size(swatch_size(ui), egui::Sense::hover());
        ui.painter().rect_filled(rect, 2.0, color);
        ui.add_enabled(enabled, Label::new(name))
            .on_disabled_hover_text(IRREGULAR_TIP);
    });
    for side in Side::BOTH {
        fixed(ui, (columns.cutoff, columns.row), Align::Min, |ui| {
            ui.spacing_mut().item_spacing.x = LIST_GAP;
            cutoff_field(ui, of, side, filters, fields);
        });
    }
    if fields.focus.as_ref() == Some(kind) {
        fields.focus = None;
    }
    fixed(ui, (columns.button, columns.row), Align::Max, |ui| {
        if enabled && filters.changed(kind) {
            let reset = ui.add(PushButton::new("Reset"));
            label_for(ui, &reset, format!("Reset Filter of {name}"));
            if reset.clicked() {
                filters.reset(kind);
                fields.forget(kind);
            }
        }
    });
}

/// The id of a cutoff's field.
fn field_id(kind: &ChannelKind, side: Side) -> egui::Id {
    egui::Id::unique(("kymo cutoff", kind.key(), side))
}

/// A type's cutoff as a field, in Hz, empty with the hint "Off" when it is off. What is typed
/// applies when the field loses the keyboard (Return or a click elsewhere): a number sets
/// it, nothing turns it off, and Esc or anything else leaves it as it was. A cutoff that
/// can't be set (see [`filters::band`]) stays in the field in the error color, the one
/// before staying in effect, until it goes together with the other field's. The up and down
/// arrow keys step it (see [`filters::step`]) and apply it at once, as far as it can be set.
fn cutoff_field(
    ui: &mut Ui,
    of: &TypeRates,
    side: Side,
    filters: &mut TypeFilters,
    fields: &mut Fields,
) {
    let kind = &of.kind;
    let id = field_id(kind, side);
    let key = (kind.clone(), side);
    if ui.memory(|m| m.has_focus(id)) {
        // Instead of moving the field's cursor.
        let steps = ui.input_mut(|i| {
            i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i32
                - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i32
        });
        if steps != 0 {
            let from = fields.cutoff(kind, side);
            let limit = of.rates.last().map_or(0.0, |rate| rate / 2.0);
            filters.set(kind, stepped(filters.band(kind), side, from, steps, limit));
            fields.typed.remove(&key);
            // Before the field has had focus for a frame, egui would also move focus with
            // them.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
    }
    let set = side.of(filters.band(kind)).map(cutoff_text);
    let set = set.unwrap_or_default();
    let typed = fields.typed.get(&key).cloned();
    let refused = typed.is_some() && !ui.memory(|m| m.has_focus(id));
    let mut text = typed.unwrap_or_else(|| set.clone());
    let em = egui::TextStyle::Body.resolve(ui.style()).size;
    let error = ui.visuals().error_fg_color;
    let output = focus::control(ui, Ring::Edge, |ui| {
        ui.add_enabled_ui(!of.rates.is_empty(), |ui| {
            TextEdit::singleline(&mut text)
                .id(id)
                .hint_text("Off")
                .desired_width(em * FIELD_EMS)
                .align(egui::Align2::RIGHT_CENTER)
                .text_color_opt(refused.then_some(error))
                .show(ui)
        })
        .inner
    });
    let response = output
        .response
        .response
        .clone()
        .on_disabled_hover_text(IRREGULAR_TIP);
    label_for(ui, &response, format!("{} of {}", side.name(), kind.name()));
    if side == Side::High && fields.focus.as_ref() == Some(kind) && !of.rates.is_empty() {
        let mut state = output.state;
        let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
        response.request_focus();
        response.scroll_to_me(None);
    }
    if response.changed() {
        fields.typed.insert(key, text);
    } else if response.lost_focus() {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            fields.typed.remove(&key);
        } else {
            fields.apply(kind, side, filters);
        }
    }
    ui.label(RichText::new(UNIT).weak());
}

/// `band` with `side`'s cutoff `steps` steps further (down if negative) from `from`, or from
/// where it is, as far as it can be set.
fn stepped(band: Band, side: Side, from: Option<Option<f64>>, steps: i32, limit: f64) -> Band {
    let mut band = band;
    let mut cutoff = from.unwrap_or_else(|| side.of(band));
    for _ in 0..steps.unsigned_abs() {
        cutoff = filters::step(side, cutoff, steps > 0, limit);
        match filters::with(band, side, cutoff) {
            Ok(next) => band = next,
            Err(_) => break,
        }
    }
    band
}
