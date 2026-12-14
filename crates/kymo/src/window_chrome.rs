//! The main window's title bar on macOS, unified with the window: transparent, its title
//! hidden, the window's content drawn under it, where egui draws the title and the toolbar
//! buttons ([`crate::ui::title_bar`]). An empty compact toolbar makes it as tall as
//! Preview's, so AppKit centers the window buttons in it. Elsewhere the window keeps the
//! system's title bar, and there is no [`Chrome`].

/// Where the window's own controls leave room for egui's, in AppKit's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insets {
    /// The title bar's height: where the window's content area begins.
    pub top: f32,
    /// The end of the window buttons (close, minimize, zoom), from the window's left edge.
    pub left: f32,
}

impl Insets {
    /// The insets in units `factor` times AppKit's points (`1 / zoom` for egui's points).
    pub fn scaled(self, factor: f32) -> Insets {
        Insets {
            top: self.top * factor,
            left: self.left * factor,
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::Chrome;

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::Cell;
    use std::ffi::CString;

    use objc2::encode::Encode;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::{
        NSApplication, NSGraphicsContext, NSToolbar, NSWindow, NSWindowButton, NSWindowStyleMask,
        NSWindowToolbarStyle,
    };
    use objc2_core_graphics::{
        CGDisplayModelNumber, CGDisplayPixelsWide, CGDisplayScreenSize, CGDisplaySerialNumber,
        CGDisplayVendorNumber,
    };
    use objc2_foundation::{
        NSNumber, NSOperatingSystemVersion, NSProcessInfo, NSUserDefaults, ns_string,
    };
    use objc2_quartz_core::CAMetalLayer;

    use super::Insets;
    use crate::display::{Monitor, plausible_width};

    /// The density macOS makes a monitor's size up from where its EDID gives none (72
    /// pixels per inch), in pixels per millimeter.
    const MADE_UP_PX_PER_MM: f64 = 72.0 / 25.4;

    /// The height of the title bar where AppKit tells none: a compact toolbar's.
    const FALLBACK_TOP: f32 = 38.0;

    /// The end of the window buttons where AppKit tells none.
    const FALLBACK_LEFT: f32 = 78.0;

    /// Adds `mouseDownCanMoveWindow`, answering NO, to `class`, winit's view's, which leaves
    /// it to `NSView`: a view that isn't opaque answers YES there, so AppKit moved the window
    /// itself on any drag that started in the title bar over the view, whatever egui did with
    /// it (a drag of the sidebar's edge moved the window, and egui never saw the button come
    /// up). egui's drag strip moves the window instead ([`crate::ui::title_bar::drag_strip`]).
    #[allow(unsafe_code)]
    fn keep_window_still(class: &AnyClass) {
        // BOOL is `bool` on Apple silicon and `signed char` on Intel: its encoding says which.
        let Ok(types) = CString::new(format!(
            "{}{}{}",
            Bool::ENCODING,
            <*mut AnyObject>::ENCODING,
            Sel::ENCODING
        )) else {
            return;
        };
        // SAFETY: `can_move_window` has the signature `types` encodes (a BOOL; self and the
        // selector), which is that of `mouseDownCanMoveWindow`, and AppKit calls it only on
        // the main thread. `class_addMethod` copies the type string and doesn't replace a
        // method the class has itself (winit's view has none; `NSView`'s stays for others).
        unsafe {
            let imp: Imp = std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
                Imp,
            >(can_move_window);
            objc2::ffi::class_addMethod(
                (class as *const AnyClass).cast_mut(),
                sel!(mouseDownCanMoveWindow),
                imp,
                types.as_ptr(),
            );
        }
    }

    /// `-[view mouseDownCanMoveWindow]`: never.
    #[allow(unsafe_code)]
    unsafe extern "C-unwind" fn can_move_window(_this: *mut AnyObject, _cmd: Sel) -> Bool {
        Bool::NO
    }

    /// The main window, its title bar unified with it.
    pub struct Chrome {
        window: Retained<NSWindow>,
        /// Empty: it only makes the title bar taller.
        toolbar: Retained<NSToolbar>,
        /// Whether Esc leaves full screen, as in macOS's own apps since macOS 26.
        esc_leaves_full_screen: bool,
        /// Whether the close button shows the dot of unsaved changes.
        edited: Cell<bool>,
        /// The insets outside full screen, last time they were looked at: full screen keeps
        /// them, so the bar's height and buttons stay where they were.
        windowed: Cell<Insets>,
    }

    impl Chrome {
        /// Gives the main window, built with its title bar transparent over the content, a
        /// compact toolbar's height. `None` off the main thread or before the window exists.
        pub fn attach() -> Option<Chrome> {
            let mtm = MainThreadMarker::new()?;
            let app = NSApplication::sharedApplication(mtm);
            let window = app
                .windows()
                .iter()
                .find(|w| w.styleMask().contains(NSWindowStyleMask::Titled))?;
            if let Some(view) = window.contentView() {
                keep_window_still(view.class());
            }
            let toolbar = NSToolbar::new(mtm);
            window.setToolbar(Some(&toolbar));
            window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
            let tahoe = NSOperatingSystemVersion {
                majorVersion: 26,
                minorVersion: 0,
                patchVersion: 0,
            };
            let esc_leaves_full_screen =
                NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(tahoe);
            Some(Chrome {
                window,
                toolbar,
                esc_leaves_full_screen,
                edited: Cell::new(false),
                windowed: Cell::new(Insets {
                    top: FALLBACK_TOP,
                    left: FALLBACK_LEFT,
                }),
            })
        }

        /// Shows the dot of unsaved changes in the close button, or takes it away: the
        /// window has no title to say so.
        pub fn set_edited(&self, edited: bool) {
            if self.edited.replace(edited) != edited {
                self.window.setDocumentEdited(edited);
            }
        }

        /// What Esc does when it has nothing else to do: leaves full screen, on macOS 26 and
        /// later, as macOS's own apps do there.
        pub fn escape(&self) {
            if self.esc_leaves_full_screen && self.full_screen() {
                self.window.toggleFullScreen(None);
            }
        }

        /// Hides the toolbar in full screen and shows it again outside it. In full screen,
        /// AppKit puts the toolbar in a strip of its own above the window's content, and as
        /// it is empty, the strip would be blank and hide egui's bar. Without it, the title
        /// bar with the window buttons slides in over the bar when the pointer reaches the
        /// top of the screen, as in other apps.
        pub fn follow_full_screen(&self) {
            let full_screen = self.full_screen();
            if self.toolbar.isVisible() == full_screen {
                self.toolbar.setVisible(!full_screen);
            }
        }

        /// Presents the frame about to be drawn in step with the window's live resize, or as
        /// soon as it is ready. eframe presents every frame of a live resize with Core
        /// Animation's transaction, so AppKit shows it together with the window's new size,
        /// but it draws each step twice: in AppKit's display pass and once more from the run
        /// loop, after that transaction has gone out. The second frame then waits for a later
        /// transaction and shows up there, at a size the window no longer has, stretched to
        /// fit: the content wiggles. So only frames drawn in the display pass (where AppKit has
        /// a graphics context current) wait for the transaction.
        #[allow(unsafe_code)]
        pub fn follow_live_resize(&self) {
            let Some(view) = self.window.contentView() else {
                return;
            };
            let in_step = view.inLiveResize() && NSGraphicsContext::currentContext().is_some();
            let Some(layer) = view.layer() else {
                return;
            };
            // SAFETY: `sublayers` is a copy of the layer's array, which holds only `CALayer`s
            // (the type objc2 gives its elements), and it is only read here. wgpu draws into a
            // Metal layer it added there.
            let sublayers = unsafe { layer.sublayers() };
            for sublayer in sublayers.iter().flat_map(|layers| layers.iter()) {
                if let Ok(metal) = sublayer.downcast::<CAMetalLayer>()
                    && metal.presentsWithTransaction() != in_step
                {
                    metal.setPresentsWithTransaction(in_step);
                }
            }
        }

        fn full_screen(&self) -> bool {
            self.window
                .styleMask()
                .contains(NSWindowStyleMask::FullScreen)
        }

        /// Where the title bar ends and the window buttons do, as the window has them
        /// outside full screen; in full screen, as they were before it.
        pub fn insets(&self) -> Insets {
            if self.full_screen() {
                return self.windowed.get();
            }
            let frame = self.window.frame();
            let content = self.window.contentLayoutRect();
            let top = (frame.size.height - (content.origin.y + content.size.height)) as f32;
            let left = self
                .window
                .standardWindowButton(NSWindowButton::ZoomButton)
                .map_or(FALLBACK_LEFT, |b| {
                    let f = b.frame();
                    (f.origin.x + f.size.width) as f32
                });
            let insets = Insets {
                top: if top > 1.0 { top } else { FALLBACK_TOP },
                left,
            };
            self.windowed.set(insets);
            insets
        }

        /// What a double click on the title bar does, as System Settings say (Desktop & Dock
        /// → Double-click a window's title bar to): zoom (the default), minimize, or nothing.
        pub fn double_click(&self) {
            let action = NSUserDefaults::standardUserDefaults()
                .stringForKey(ns_string!("AppleActionOnDoubleClick"))
                .map(|s| s.to_string());
            match action.as_deref() {
                Some("Minimize") => self.window.performMiniaturize(None),
                Some("None") => {}
                _ => self.window.performZoom(None),
            }
        }

        /// The monitor the window is on: its size in the window's pixels, keyed by its
        /// maker, model and serial number, with the width macOS reports for it (from its
        /// EDID). macOS makes a size up from 72 pixels per inch where the EDID gives none;
        /// that one doesn't count. Pixels and size come from the same screen, also while
        /// the window moves to another. `None` if the window is on no screen.
        pub fn monitor(&self) -> Option<Monitor> {
            let screen = self.window.screen()?;
            let frame = screen.frame();
            let backing = screen.backingScaleFactor();
            let pixels = [
                (frame.size.width * backing).round() as u32,
                (frame.size.height * backing).round() as u32,
            ];
            let number = screen
                .deviceDescription()
                .objectForKey(ns_string!("NSScreenNumber"))?
                .downcast::<NSNumber>()
                .ok()?
                .unsignedIntValue();
            let size = CGDisplayScreenSize(number);
            let made_up = size.width * MADE_UP_PX_PER_MM;
            let width_points = CGDisplayPixelsWide(number) as f64;
            let reported = ((made_up - width_points).abs() > 0.01 * width_points)
                .then(|| plausible_width(pixels, [size.width, size.height]))
                .flatten();
            Some(Monitor {
                pixels,
                key: format!(
                    "mac:{:x}:{:x}:{:x}",
                    CGDisplayVendorNumber(number),
                    CGDisplayModelNumber(number),
                    CGDisplaySerialNumber(number)
                ),
                reported_width_mm: reported,
            })
        }
    }
}

/// Without macOS's unified title bar, there is never one.
#[cfg(not(target_os = "macos"))]
pub struct Chrome(std::convert::Infallible);

#[cfg(not(target_os = "macos"))]
impl Chrome {
    pub fn attach() -> Option<Chrome> {
        None
    }

    pub fn set_edited(&self, _: bool) {
        match self.0 {}
    }

    pub fn escape(&self) {
        match self.0 {}
    }

    pub fn follow_full_screen(&self) {
        match self.0 {}
    }

    pub fn follow_live_resize(&self) {
        match self.0 {}
    }

    pub fn insets(&self) -> Insets {
        match self.0 {}
    }

    pub fn double_click(&self) {
        match self.0 {}
    }

    pub fn monitor(&self) -> Option<crate::display::Monitor> {
        match self.0 {}
    }
}
