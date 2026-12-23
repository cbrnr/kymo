//! What sets the display filters: Apply Filters, the Filters window, the status line's
//! cutoffs, and Remove Offset while a high-pass removes it.

use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use kymo::app::KymoApp;
use kymo::filters::{OFF, Refused, Side, TypeFilters, band, starting_band, step};
use kymo::ui::Overlay;
use kymo_core::filter::Band;
use kymo_core::{ChannelId, ChannelKind};
use kymo_testgen::TempFile;

use crate::ui::{
    SIZE, builder, change_type, checked, choose, close_popup, command, in_toolbar,
    open_channel_types, press, ready, step_until, type_options, typed_preset, viewer, window,
    window_from,
};

fn hz(high: Option<f64>, low: Option<f64>) -> Band {
    band(high, low).unwrap()
}

fn shift_command() -> Modifiers {
    command() | Modifiers::SHIFT
}

/// Steps until the traces are drawn as the filters say.
fn settled(harness: &mut Harness<'_, KymoApp>) {
    harness.run_steps(2);
    step_until(harness, "the traces", |app| app.viewer().unwrap().settled());
    harness.run_steps(2);
}

/// Opens the Filters window and waits until it has faded in.
fn open_filters(harness: &mut Harness<'_, KymoApp>) {
    press(harness, shift_command(), Key::D);
    harness.run_steps(10);
    assert!(harness.state().filters_open());
}

fn cutoffs(harness: &Harness<'_, KymoApp>, kind: &ChannelKind) -> Band {
    harness.state().settings().filters.band(kind)
}

fn field_text(harness: &Harness<'_, KymoApp>, field: &str) -> String {
    let node = harness.get_by_role_and_label(Role::TextInput, field);
    node.accesskit_node().value().unwrap_or_default()
}

/// Types `text` in a field in place of what it holds, leaving the keyboard there.
fn type_in(harness: &mut Harness<'_, KymoApp>, field: &str, text: &str) {
    harness
        .get_by_role_and_label(Role::TextInput, field)
        .focus();
    harness.run_steps(2);
    press(harness, command(), Key::A);
    press(harness, Modifiers::NONE, Key::Backspace);
    if !text.is_empty() {
        harness
            .get_by_role_and_label(Role::TextInput, field)
            .type_text(text);
    }
    harness.run_steps(2);
}

/// [`type_in`], then Return.
fn enter(harness: &mut Harness<'_, KymoApp>, field: &str, text: &str) {
    type_in(harness, field, text);
    press(harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(2);
}

fn shows(harness: &Harness<'_, KymoApp>, text: &str) -> bool {
    harness.query_by_label(text).is_some()
}

const TOO_LOW: &str = "EEG: The lowest cutoff is 0.1 Hz.";
const EMPTY: &str = "EEG: The high-pass must be below the low-pass.";

/// Stepping goes through 0.1, 0.2, 0.3, 0.5, 0.7, 1 … Hz, off below the lowest high-pass and
/// above the highest low-pass that applies.
#[test]
fn cutoffs_step_through_the_series_and_off_at_its_end() {
    let up = |side, from: Option<f64>, n: usize| -> Vec<Option<f64>> {
        std::iter::successors(Some(from), |c| Some(step(side, *c, true, 125.0)))
            .take(n)
            .collect()
    };
    let steps = [0.1, 0.2, 0.3, 0.5, 0.7, 1.0, 2.0, 3.0, 5.0, 7.0, 10.0, 20.0];
    let mut want = vec![None];
    want.extend(steps.map(Some));
    assert_eq!(up(Side::High, None, 13), want);
    for pair in want.windows(2) {
        assert_eq!(step(Side::High, pair[1], false, 125.0), pair[0]);
    }
    assert_eq!(
        up(Side::Low, Some(65.0), 4),
        [Some(65.0), Some(70.0), Some(100.0), None]
    );
    assert_eq!(step(Side::Low, None, true, 125.0), None);
    assert_eq!(step(Side::Low, None, false, 125.0), Some(100.0));
    assert_eq!(step(Side::Low, None, false, 100.0), Some(70.0));
    assert_eq!(step(Side::Low, Some(0.1), false, 125.0), Some(0.1));
    // From a cutoff that was refused.
    assert_eq!(step(Side::High, Some(0.03), true, 125.0), Some(0.1));
}

#[test]
fn types_start_with_the_usual_cutoffs() {
    let start = |name: &str| starting_band(&ChannelKind::named(name));
    for name in ["EEG", "MAG", "GRAD", "EOG", "HEOG", "VEOG", "ECG"] {
        assert_eq!(start(name), hz(Some(0.5), Some(40.0)), "{name}");
    }
    for name in ["sEEG", "ECoG", "DBS"] {
        assert_eq!(start(name), hz(Some(0.5), None), "{name}");
    }
    assert_eq!(start("EMG"), hz(Some(10.0), None));
    for name in ["misc", "Resp", "Temperature", "stim", "Gaze"] {
        assert_eq!(start(name), OFF, "{name}");
    }
    assert_eq!(band(Some(0.1), Some(0.2)), Ok(hz(Some(0.1), Some(0.2))));
    assert_eq!(band(Some(0.09), None), Err(Refused::TooLow));
    assert_eq!(band(None, Some(0.0)), Err(Refused::TooLow));
    assert_eq!(band(Some(5.0), Some(5.0)), Err(Refused::Empty));
}

/// Apply Filters by its key, its menu item and its toolbar button, all showing whether it is
/// on; amplitudes stay as they are. The status line has the cutoffs of what is drawn.
#[test]
fn apply_filters_filters_what_the_status_line_says() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    let button = |h: &Harness<'_, KymoApp>| {
        let mut nodes = h.query_all_by_label("Apply Filters").filter(in_toolbar);
        nodes.next().unwrap().accesskit_node().toggled() == Some(Toggled::True)
    };
    let amplitude = |h: &Harness<'_, KymoApp>| viewer(h).view().channel_amplitude(ChannelId(0));
    let before = amplitude(&harness);
    assert!(!harness.state().filters_on() && !button(&harness));
    assert_eq!(viewer(&harness).status().filters, "");

    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    assert!(harness.state().filters_on() && button(&harness));
    assert!(checked(&mut harness, "View", "Apply Filters"));
    assert!(viewer(&harness).signal().is_filtered());
    assert_eq!(viewer(&harness).status().filters, "0.5–40 Hz");
    assert_eq!(amplitude(&harness), before);

    // One type apart from the others.
    let mut settings = harness.state().settings().clone();
    settings.filters.set(&ChannelKind::EOG, OFF);
    settings
        .filters
        .set(&ChannelKind::ECG, hz(None, Some(20.0)));
    harness.state_mut().set_settings(settings);
    settled(&mut harness);
    assert_eq!(
        viewer(&harness).status().filters,
        "EEG 0.5–40 Hz · ECG ≤ 20 Hz"
    );

    // What is set but can't apply at 512 Hz isn't drawn, nor named.
    let mut settings = harness.state().settings().clone();
    let too_high = hz(Some(0.5), Some(300.0));
    settings.filters.set(&ChannelKind::EEG, too_high);
    harness.state_mut().set_settings(settings);
    settled(&mut harness);
    assert_eq!(
        viewer(&harness).status().filters,
        "EEG ≥ 0.5 Hz · ECG ≤ 20 Hz"
    );

    choose(&mut harness, "View", "Apply Filters");
    settled(&mut harness);
    assert!(!harness.state().filters_on());
    assert!(!viewer(&harness).signal().is_filtered());
    assert_eq!(viewer(&harness).status().filters, "");
    harness
        .query_all_by_label("Apply Filters")
        .find(in_toolbar)
        .unwrap()
        .click();
    settled(&mut harness);
    assert!(viewer(&harness).signal().is_filtered());
}

/// Every recording opens as recorded, the cutoffs staying.
#[test]
fn recordings_open_with_filters_off() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    let mut settings = harness.state().settings().clone();
    settings.filters.set(&ChannelKind::EEG, hz(Some(2.0), None));
    harness.state_mut().set_settings(settings);
    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    assert_eq!(
        viewer(&harness).status().filters,
        "EEG ≥ 2 Hz · EOG, ECG 0.5–40 Hz"
    );
    let ctx = harness.ctx.clone();
    harness.state_mut().open(&ctx, file.path().to_owned());
    harness.step();
    ready(&mut harness);
    settled(&mut harness);
    assert!(!harness.state().filters_on());
    assert!(!viewer(&harness).signal().is_filtered());
    assert_eq!(cutoffs(&harness, &ChannelKind::EEG), hz(Some(2.0), None));
}

/// Where no channel would be filtered, Apply Filters opens the window to set a cutoff.
#[test]
fn apply_filters_opens_the_window_without_cutoffs() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    let mut settings = harness.state().settings().clone();
    for kind in [ChannelKind::EEG, ChannelKind::EOG, ChannelKind::ECG] {
        settings.filters.set(&kind, OFF);
    }
    // Cutoffs of types the recording doesn't have, or too high for it, don't count.
    settings
        .filters
        .set(&ChannelKind::EEG, hz(None, Some(256.0)));
    harness.state_mut().set_settings(settings);
    press(&mut harness, command(), Key::D);
    harness.run_steps(10);
    assert!(harness.state().filters_open() && !harness.state().filters_on());
    assert_eq!(harness.state().active_window(), Some(Overlay::Filters));

    // With one set, it applies, from the window too, whose switch follows.
    enter(&mut harness, "High-Pass of EEG", "1");
    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    assert!(harness.state().filters_on() && viewer(&harness).signal().is_filtered());
    let switch = harness
        .query_all_by_label("Apply Filters")
        .find(|n| !in_toolbar(n))
        .unwrap();
    assert_eq!(switch.accesskit_node().toggled(), Some(Toggled::True));
    switch.click();
    settled(&mut harness);
    assert!(!harness.state().filters_on() && !viewer(&harness).signal().is_filtered());

    // It is about the open recording, so it closes with it, however fast the next one opens.
    press(&mut harness, command(), Key::I);
    harness.run_steps(2);
    assert!(harness.state().filters_open() && harness.state().info_open());
    let ctx = harness.ctx.clone();
    harness.state_mut().open(&ctx, file.path().to_owned());
    std::thread::sleep(std::time::Duration::from_millis(300));
    harness.run_steps(2);
    assert!(!harness.state().filters_open() && !harness.state().info_open());
}

/// What is typed in a cutoff's field applies on Return, a comma as a decimal point, nothing
/// as off; what can't be read or is taken back with Esc changes nothing.
#[test]
fn cutoff_fields_take_what_is_typed() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    press(&mut harness, command(), Key::D);
    open_filters(&mut harness);
    let eeg = ChannelKind::EEG;
    let (high, low) = ("High-Pass of EEG", "Low-Pass of EEG");
    assert_eq!(field_text(&harness, high), "0.5");
    assert_eq!(field_text(&harness, low), "40");
    // The Status channel is stim.
    assert!(!shows(&harness, "High-Pass of Stim"));

    type_in(&mut harness, high, "0,3");
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(0.5), Some(40.0)), "typing");
    press(&mut harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(2);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(0.3), Some(40.0)));
    settled(&mut harness);
    let drawn = viewer(&harness).signal().band(ChannelId(0));
    assert_eq!(drawn, Some(hz(Some(0.3), Some(40.0))));
    enter(&mut harness, high, " 2.5 Hz ");
    assert_eq!(field_text(&harness, high), "2.5");
    enter(&mut harness, high, "nonsense");
    assert_eq!(field_text(&harness, high), "2.5");
    enter(&mut harness, low, "");
    assert_eq!(field_text(&harness, low), "");
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(2.5), None));
    enter(&mut harness, low, "off");
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(2.5), None));
    type_in(&mut harness, high, "7");
    press(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    // As in every window, it closes this one too.
    assert!(!harness.state().filters_open());
    open_filters(&mut harness);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(2.5), None));
    assert_eq!(field_text(&harness, high), "2.5");

    // Reset only where something changed.
    assert!(!shows(&harness, "Reset Filter of EOG"));
    harness.get_by_label("Reset Filter of EEG").click();
    harness.run_steps(2);
    assert_eq!(harness.state().settings().filters, TypeFilters::default());
    assert_eq!(field_text(&harness, high), "0.5");
    assert!(!shows(&harness, "Reset Filter of EEG"));
}

/// Cutoffs that can't be set stay in their field with the reason below, the ones before in
/// effect, until the other field makes them possible or they are replaced.
#[test]
fn refused_cutoffs_say_why() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    open_filters(&mut harness);
    let eeg = ChannelKind::EEG;
    let start = starting_band(&eeg);
    let (high, low) = ("High-Pass of EEG", "Low-Pass of EEG");

    type_in(&mut harness, high, "0.05");
    assert!(!shows(&harness, TOO_LOW), "while typing");
    press(&mut harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(2);
    assert!(shows(&harness, TOO_LOW));
    assert_eq!(field_text(&harness, high), "0.05");
    assert_eq!(cutoffs(&harness, &eeg), start);
    enter(&mut harness, high, "0.1");
    assert!(!shows(&harness, TOO_LOW));
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(0.1), Some(40.0)));

    // Above the low-pass, until that is higher.
    enter(&mut harness, high, "50");
    assert!(shows(&harness, EMPTY));
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(0.1), Some(40.0)));
    enter(&mut harness, low, "30");
    assert!(shows(&harness, EMPTY));
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(0.1), Some(30.0)));
    enter(&mut harness, low, "100");
    assert!(!shows(&harness, EMPTY));
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(50.0), Some(100.0)));

    // Closed, the window forgets what was refused.
    enter(&mut harness, low, "20");
    assert!(shows(&harness, EMPTY));
    press(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(10);
    assert!(!harness.state().filters_open());
    open_filters(&mut harness);
    assert!(!shows(&harness, EMPTY));
    assert_eq!(field_text(&harness, low), "100");
}

/// The arrow keys step a cutoff and apply it at once, from what is typed, as far as the
/// other one lets it.
#[test]
fn arrow_keys_step_cutoffs() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    open_filters(&mut harness);
    let eeg = ChannelKind::EEG;
    let (high, low) = ("High-Pass of EEG", "Low-Pass of EEG");
    let arrows = |h: &mut Harness<'_, KymoApp>, key: Key, n: usize| {
        for _ in 0..n {
            press(h, Modifiers::NONE, key);
            h.run_steps(2);
        }
    };
    harness.get_by_role_and_label(Role::TextInput, high).focus();
    harness.run_steps(2);
    arrows(&mut harness, Key::ArrowUp, 1);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(0.7), Some(40.0)));
    assert_eq!(field_text(&harness, high), "0.7");
    arrows(&mut harness, Key::ArrowDown, 5);
    assert_eq!(cutoffs(&harness, &eeg), hz(None, Some(40.0)));
    type_in(&mut harness, high, "9");
    arrows(&mut harness, Key::ArrowUp, 5);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(30.0), Some(40.0)));
    harness.get_by_role_and_label(Role::TextInput, low).focus();
    harness.run_steps(2);
    arrows(&mut harness, Key::ArrowDown, 3);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(30.0), Some(40.0)));
    // At 512 Hz.
    arrows(&mut harness, Key::ArrowUp, 4);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(30.0), Some(200.0)));
    arrows(&mut harness, Key::ArrowUp, 1);
    assert_eq!(cutoffs(&harness, &eeg), hz(Some(30.0), None));
}

/// A type's menu opens the window with the keyboard in its first field, the status line's
/// cutoffs open it too.
#[test]
fn a_types_menu_and_the_status_line_open_the_window() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    type_options(&mut harness, "EOG channels");
    harness.get_by_label(kymo::ui::types::FILTER).click();
    harness.run_steps(12);
    assert!(harness.state().filters_open());
    assert_eq!(harness.state().active_window(), Some(Overlay::Filters));
    let field = harness.get_by_role_and_label(Role::TextInput, "High-Pass of EOG");
    assert!(field.accesskit_node().is_focused());
    // In place of what the field holds, which is selected.
    field.type_text("3");
    harness.run_steps(2);
    press(&mut harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(2);
    assert_eq!(
        cutoffs(&harness, &ChannelKind::EOG),
        hz(Some(3.0), Some(40.0))
    );
    press(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(10);
    assert!(!harness.state().filters_open());

    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    let text = viewer(&harness).status().filters.clone();
    assert!(text.contains("EOG 3–40 Hz"), "{text}");
    harness.get_by_label(&text).click();
    harness.run_steps(10);
    assert!(harness.state().filters_open());
}

/// While a high-pass removes a type's offset, its Remove Offset is checked and can't be
/// changed, in the sidebar and in Channel Types; what was set is back without it. A low-pass
/// alone leaves it.
#[test]
fn a_high_pass_takes_over_remove_offset() {
    let file = typed_preset();
    let mut harness = window_from(builder().with_size(SIZE + vec2(200.0, 300.0)), file.path());
    ready(&mut harness);
    let mut settings = harness.state().settings().clone();
    settings.types.set_remove_offset(&ChannelKind::EEG, false);
    settings
        .filters
        .set(&ChannelKind::ECG, hz(None, Some(20.0)));
    harness.state_mut().set_settings(settings);
    // Checked, and enabled, in a type's menu.
    let in_menu = |h: &mut Harness<'_, KymoApp>, kind: &str| {
        type_options(h, &format!("{kind} channels"));
        let label = format!("Remove Offset of {kind}");
        let node = h.get_by_label(&label);
        let node = node.accesskit_node();
        let state = (node.toggled() == Some(Toggled::True), !node.is_disabled());
        close_popup(h);
        state
    };
    assert_eq!(in_menu(&mut harness, "EEG"), (false, true));
    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    assert_eq!(in_menu(&mut harness, "EEG"), (true, false));
    assert_eq!(in_menu(&mut harness, "ECG"), (true, true));
    let types = &harness.state().settings().types;
    assert!(!types.remove_offset(&ChannelKind::EEG));

    open_channel_types(&mut harness);
    let in_window = |h: &Harness<'_, KymoApp>, kind: &str| {
        let label = format!("Remove Offset of {kind}");
        let node = h.get_by_role_and_label(Role::CheckBox, &label);
        let node = node.accesskit_node();
        (node.toggled() == Some(Toggled::True), !node.is_disabled())
    };
    assert_eq!(in_window(&harness, "EEG"), (true, false));
    assert_eq!(in_window(&harness, "ECG"), (true, true));
    // Its other settings can be changed meanwhile, without storing what is shown.
    harness.get_by_label("Scale Each EEG Channel").click();
    harness.run_steps(2);
    let types = &harness.state().settings().types;
    assert!(types.own_scale(&ChannelKind::EEG) && !types.remove_offset(&ChannelKind::EEG));
    // Reset is about the window's settings, not the cutoffs.
    harness.state_mut().set_filters_on(false);
    settled(&mut harness);
    assert_eq!(in_window(&harness, "EEG"), (false, true));
    harness.get_by_label("Reset EEG").click();
    harness.run_steps(2);
    assert!(
        harness
            .state()
            .settings()
            .filters
            .changed(&ChannelKind::ECG)
    );
}

/// Channels on irregular time stamps can't be filtered: their type's row is grayed out. A
/// cutoff that isn't below half the sampling rate is named.
#[test]
fn cutoffs_that_cannot_apply_are_named() {
    let file = TempFile::preset("xdf-irregular");
    let mut harness = window(file.path());
    ready(&mut harness);
    open_filters(&mut harness);
    let kinds = viewer(&harness).view().kinds();
    let recording = &viewer(&harness).document().recording;
    let irregular = |kind: &ChannelKind| {
        let mut channels = recording.channels().iter();
        channels.all(|c| c.kind != *kind || recording.grid(c.grid).times().is_some())
    };
    let mut seen = [0; 2];
    for kind in kinds.iter().filter(|k| !k.is_stim()) {
        let name = format!("High-Pass of {}", kind.name());
        let field = harness.get_by_role_and_label(Role::TextInput, &name);
        let disabled = field.accesskit_node().is_disabled();
        assert_eq!(disabled, irregular(kind), "{name}");
        seen[usize::from(disabled)] += 1;
    }
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");

    let skipped = "EEG: 130 Hz is not applied because it is not below half the sampling rate.";
    assert!(!shows(&harness, skipped));
    enter(&mut harness, "Low-Pass of EEG", "130");
    assert!(shows(&harness, skipped));
    enter(&mut harness, "Low-Pass of EEG", "124");
    assert!(!shows(&harness, skipped));
}

/// Channels of one type at several rates: a cutoff too high for some applies to the others,
/// and Remove Offset stays as set while the high-pass leaves some out.
#[test]
fn cutoffs_apply_at_the_rates_they_can() {
    let file = {
        let mut spec = kymo_testgen::Spec::preset("bdf+c-small").unwrap();
        spec.channels[1].samples_per_record /= 4;
        let file = TempFile::new(spec.format.extension());
        kymo_testgen::write(&spec, file.path()).unwrap();
        file
    };
    let mut harness = window(file.path());
    ready(&mut harness);
    open_filters(&mut harness);
    enter(&mut harness, "Low-Pass of EEG", "");
    enter(&mut harness, "High-Pass of EEG", "70");
    assert!(shows(
        &harness,
        "EEG: 70 Hz is not applied to channels sampled at 128 Hz or less."
    ));
    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    let viewer = viewer(&harness);
    assert!(viewer.signal().filters(ChannelId(0)) && !viewer.signal().filters(ChannelId(1)));
    assert_eq!(viewer.high_passed_types(), []);
    assert_eq!(viewer.status().filters, "EEG ≥ 70 Hz");
}

/// Channels given another type while filters are on get that type's cutoffs, in the status
/// line and the window too.
#[test]
fn new_types_are_listed() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    press(&mut harness, command(), Key::D);
    settled(&mut harness);
    open_filters(&mut harness);
    assert!(!shows(&harness, "High-Pass of EMG"));
    press(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(10);
    change_type(&mut harness, "A1", &["Other Types", "EMG"]);
    settled(&mut harness);
    let text = viewer(&harness).status().filters.clone();
    assert!(text.ends_with("EMG ≥ 10 Hz"), "{text}");
    open_filters(&mut harness);
    assert!(shows(&harness, "High-Pass of EMG"));
}
