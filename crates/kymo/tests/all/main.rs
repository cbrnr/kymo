//! Integration tests of the viewer, one module per area.
//!
//! One binary for all of them, so they link once and run in parallel.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used)]

mod common;

mod adapter;
mod annotations;
mod app_mode;
mod axis;
mod display;
mod dotted;
mod drum;
mod elastic;
mod filter_controls;
mod filters;
mod fonts;
mod frame;
mod history;
mod icon;
mod keymap;
mod measure;
mod menu;
mod minimap;
mod motion;
mod native_menu;
mod opened;
mod palette;
mod playback;
mod readout;
mod render;
mod row_values;
mod save;
mod scale;
mod scale_bar;
mod settings;
mod shortcuts;
mod stim_annotations;
mod theme;
mod types;
mod ui;
mod view;
mod widgets;
