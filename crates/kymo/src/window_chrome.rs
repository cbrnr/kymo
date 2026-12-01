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
    /// The end of the window buttons (close, minimize, zoom), from the window's left edge;
    /// 0 in full screen, which has none.
    pub left: f32,
}

#[cfg(target_os = "macos")]
pub use mac::Chrome;

#[cfg(target_os = "macos")]
mod mac {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplication, NSToolbar, NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowToolbarStyle,
    };
    use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo, NSUserDefaults, ns_string};

    use super::Insets;

    /// The height of the title bar where AppKit tells none: a compact toolbar's.
    const FALLBACK_TOP: f32 = 38.0;

    /// The end of the window buttons where AppKit tells none.
    const FALLBACK_LEFT: f32 = 78.0;

    /// The main window, its title bar unified with it.
    pub struct Chrome {
        window: Retained<NSWindow>,
        title_at_left: bool,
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
            window.setToolbar(Some(&NSToolbar::new(mtm)));
            window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
            let tahoe = NSOperatingSystemVersion {
                majorVersion: 26,
                minorVersion: 0,
                patchVersion: 0,
            };
            let title_at_left = NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(tahoe);
            Some(Chrome {
                window,
                title_at_left,
            })
        }

        /// Whether window titles start at the left, after the toolbar buttons before them
        /// (macOS 26 and later), rather than in the middle.
        pub fn title_at_left(&self) -> bool {
            self.title_at_left
        }

        /// Where the title bar ends and the window buttons do, as the window has them now.
        pub fn insets(&self) -> Insets {
            let frame = self.window.frame();
            let content = self.window.contentLayoutRect();
            let top = (frame.size.height - (content.origin.y + content.size.height)) as f32;
            let full_screen = self
                .window
                .styleMask()
                .contains(NSWindowStyleMask::FullScreen);
            let left = if full_screen {
                0.0
            } else {
                self.window
                    .standardWindowButton(NSWindowButton::ZoomButton)
                    .map_or(FALLBACK_LEFT, |b| {
                        let f = b.frame();
                        (f.origin.x + f.size.width) as f32
                    })
            };
            Insets {
                top: if top > 1.0 { top } else { FALLBACK_TOP },
                left,
            }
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

    pub fn title_at_left(&self) -> bool {
        match self.0 {}
    }

    pub fn insets(&self) -> Insets {
        match self.0 {}
    }

    pub fn double_click(&self) {
        match self.0 {}
    }
}
