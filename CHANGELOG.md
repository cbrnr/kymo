# Changelog

## [UNRELEASED] · 2026-12-30
### ✨ Added
- Add Go → Play (Space) and Go → Playback Speed to scroll through a recording automatically ([#115](https://github.com/cbrnr/kymo/pull/115) by [Clemens Brunner](https://github.com/cbrnr)).
- Add a drum beside the minimap that turns with the recording and plays or pauses it with a click ([#116](https://github.com/cbrnr/kymo/pull/116) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Always show the signals in the minimap and remove its Show Signals option ([#116](https://github.com/cbrnr/kymo/pull/116) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Keep the checkmark when choosing the menu item that is already checked, such as the current stim annotation rule ([#115](https://github.com/cbrnr/kymo/pull/115) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep the window from looking inactive on Windows when Kymo starts ([#118](https://github.com/cbrnr/kymo/pull/118) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.7.0] · 2026-12-24
### ✨ Added
- Add View → Apply Filters to show channels filtered with a high-pass and a low-pass per channel type ([#110](https://github.com/cbrnr/kymo/pull/110), [#111](https://github.com/cbrnr/kymo/pull/111) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Rename Remove Drift to Remove Offset ([#108](https://github.com/cbrnr/kymo/pull/108) by [Clemens Brunner](https://github.com/cbrnr)).
- Show a warning instead of events for trigger (stim) channels that change too often to hold event codes ([#102](https://github.com/cbrnr/kymo/pull/102) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Stop drawing a flat line at the row's edge where a trigger (stim) channel lies beyond its row ([#113](https://github.com/cbrnr/kymo/pull/113) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep traces centered when going back to a part of the recording right after leaving it ([#112](https://github.com/cbrnr/kymo/pull/112) by [Clemens Brunner](https://github.com/cbrnr)).
- Shorten long texts in the status line instead of drawing them over each other ([#104](https://github.com/cbrnr/kymo/pull/104) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep the previously saved annotations or channels file if saving over it fails ([#102](https://github.com/cbrnr/kymo/pull/102) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep Kymo from crashing when the disk is full ([#101](https://github.com/cbrnr/kymo/pull/101) by [Clemens Brunner](https://github.com/cbrnr)).
- Open recordings when the disk cache can't be written, keeping their overviews in memory ([#101](https://github.com/cbrnr/kymo/pull/101) by [Clemens Brunner](https://github.com/cbrnr)).
- Open XDF files with many labeled channels and small chunks much faster ([#101](https://github.com/cbrnr/kymo/pull/101) by [Clemens Brunner](https://github.com/cbrnr)).
- Load, merge, undo and redo thousands of annotations without a delay ([#101](https://github.com/cbrnr/kymo/pull/101) by [Clemens Brunner](https://github.com/cbrnr)).
- Remove a short freeze when a recording's overview is finished ([#101](https://github.com/cbrnr/kymo/pull/101) by [Clemens Brunner](https://github.com/cbrnr)).
- Fit trigger (stim) channels to their largest code in view with Auto Scale ([#100](https://github.com/cbrnr/kymo/pull/100) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.6.0] · 2026-12-18
### ✨ Added
- Add View → Paper Scale to show amplitudes per millimeter and time as a paper speed, with standards per channel type and a screen calibration in Settings ([#94](https://github.com/cbrnr/kymo/pull/94) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Match the Channel Types window to the sidebar and step its Paper Scale fields with the arrow keys ([#98](https://github.com/cbrnr/kymo/pull/98) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Keep the status line from shifting partway through a zoom ([#97](https://github.com/cbrnr/kymo/pull/97) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.5.1] · 2026-12-11
### 🌀 Changed
- Stop Tab from moving the keyboard focus through the main window's controls while a recording is open ([#92](https://github.com/cbrnr/kymo/pull/92) by [Clemens Brunner](https://github.com/cbrnr)).
- Press the default button of a dialog with Return and its Cancel button with Esc ([#91](https://github.com/cbrnr/kymo/pull/91) by [Clemens Brunner](https://github.com/cbrnr)).
- Select radio buttons and open pop-up menus with the arrow keys, which move the keyboard focus only in dialogs on Windows and Linux ([#91](https://github.com/cbrnr/kymo/pull/91) by [Clemens Brunner](https://github.com/cbrnr)).
- Show a ring around the control that has the keyboard focus in dialogs and on the start screen ([#91](https://github.com/cbrnr/kymo/pull/91) by [Clemens Brunner](https://github.com/cbrnr)).
- Draw native buttons on macOS with the default button of a dialog in the accent color ([#85](https://github.com/cbrnr/kymo/pull/85) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Keep the keyboard focus on a pop-up menu after it closes ([#91](https://github.com/cbrnr/kymo/pull/91) by [Clemens Brunner](https://github.com/cbrnr)).
- Move the keyboard focus into a window opened with a keyboard shortcut ([#91](https://github.com/cbrnr/kymo/pull/91) by [Clemens Brunner](https://github.com/cbrnr)).
- Send keys only to the active window so that Tab, the arrow keys and Esc no longer affect the traces or other open windows ([#86](https://github.com/cbrnr/kymo/pull/86) by [Clemens Brunner](https://github.com/cbrnr)).
- Show which toolbar buttons are on (Edit Annotations, Minimap) in light mode as well ([#84](https://github.com/cbrnr/kymo/pull/84) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.5.0] · 2026-12-07
### ✨ Added
- Add a Default Channels setting for how many channels a recording opens with ([#82](https://github.com/cbrnr/kymo/pull/82) by [Clemens Brunner](https://github.com/cbrnr)).
- Hide the menu bar on Windows and Linux by default, with its menus under a menu button at the toolbar's left end (or F10); View → Show Menu Bar brings it back ([#80](https://github.com/cbrnr/kymo/pull/80) by [Clemens Brunner](https://github.com/cbrnr)).
- Add a toolbar under the menu bar on Windows and Linux, with the same buttons as on macOS ([#78](https://github.com/cbrnr/kymo/pull/78) by [Clemens Brunner](https://github.com/cbrnr)).
- Add toolbar buttons for zooming, scaling, editing annotations, the minimap and recording info to the title bar on macOS, which also shows the recording's name while the sidebar is hidden ([#74](https://github.com/cbrnr/kymo/pull/74) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Always open a recording with Auto Scale, its traces appearing fitted rather than animating there, without a setting for it ([#81](https://github.com/cbrnr/kymo/pull/81) by [Clemens Brunner](https://github.com/cbrnr)).
- Make BioSemi's external electrodes (EXG1, EXG2, …) in BDF files Misc channels instead of EEG ([#81](https://github.com/cbrnr/kymo/pull/81) by [Clemens Brunner](https://github.com/cbrnr)).
- Animate zooming, scaling, showing more or fewer channels, and moving through the recording and the channels with keys, menus and buttons, unless animations are off ([#77](https://github.com/cbrnr/kymo/pull/77) by [Clemens Brunner](https://github.com/cbrnr)).
- Raise the window's minimum size to 640 × 480 ([#74](https://github.com/cbrnr/kymo/pull/74) by [Clemens Brunner](https://github.com/cbrnr)).
- Slide the sidebar in and out when showing or hiding it, unless animations are off ([#69](https://github.com/cbrnr/kymo/pull/69) by [Clemens Brunner](https://github.com/cbrnr)).
- Remove the Clear button from the start screen; File → Open Recent → Clear Menu still clears the list ([#72](https://github.com/cbrnr/kymo/pull/72) by [Clemens Brunner](https://github.com/cbrnr)).
- Always draw anti-aliased traces, without a setting for it ([#73](https://github.com/cbrnr/kymo/pull/73) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Fix jerky window resizing on Windows, where the window's contents lagged behind with a white edge ([#79](https://github.com/cbrnr/kymo/pull/79) by [Clemens Brunner](https://github.com/cbrnr)).
- Fix jerky window resizing on macOS, where the window's contents wiggled ([#76](https://github.com/cbrnr/kymo/pull/76) by [Clemens Brunner](https://github.com/cbrnr)).
- Fix Tab on the start screen, which now switches between the list of recent recordings and Open… ([#72](https://github.com/cbrnr/kymo/pull/72) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep a recording's newly built overview in the disk cache when the cache is trimmed while the recording opens ([#68](https://github.com/cbrnr/kymo/pull/68) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.4.0] · 2026-12-04
### ✨ Added
- Unify the title bar with the window on macOS, with the sidebar reaching up to the top edge ([#57](https://github.com/cbrnr/kymo/pull/57) by [Clemens Brunner](https://github.com/cbrnr)).
- Hide or show the status bar with View → Show Status Bar ([#59](https://github.com/cbrnr/kymo/pull/59) by [Clemens Brunner](https://github.com/cbrnr)).
- Show clock times instead of times from the start with View → Show Clock Time ([#56](https://github.com/cbrnr/kymo/pull/56) by [Clemens Brunner](https://github.com/cbrnr)).
- Choose how wide traces are drawn in Settings (Thin, Medium or Thick); traces are thicker by default ([#51](https://github.com/cbrnr/kymo/pull/51) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Always use the system font on macOS and Windows, without a setting for it ([#63](https://github.com/cbrnr/kymo/pull/63) by [Clemens Brunner](https://github.com/cbrnr)).
- Set the traces and the status line off from the sidebar in a lighter (in dark mode, darker) color, with the status line under the traces only ([#62](https://github.com/cbrnr/kymo/pull/62) by [Clemens Brunner](https://github.com/cbrnr)).
- Put the close button of windows and dialogs at the left end of their title bar on macOS ([#54](https://github.com/cbrnr/kymo/pull/54) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Fix a crash at start on Windows with some older Intel GPUs by drawing with DirectX 12 instead of Vulkan ([#61](https://github.com/cbrnr/kymo/pull/61) by [Clemens Brunner](https://github.com/cbrnr)).
- Fix the rightmost pixel column of traces sometimes being drawn twice, slightly darker ([#58](https://github.com/cbrnr/kymo/pull/58) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep buttons highlighted while held down and click them when released, however long they were held ([#55](https://github.com/cbrnr/kymo/pull/55) by [Clemens Brunner](https://github.com/cbrnr)).
- Fix a crash on macOS when resizing or clicking in a file dialog ([#50](https://github.com/cbrnr/kymo/pull/50) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.3.0] · 2026-11-30
### ✨ Added
- Rubber-band trackpad scrolling at the recording's edges on macOS, and pinch instead of modifier-scrolling to zoom and scale ([#47](https://github.com/cbrnr/kymo/pull/47) by [Clemens Brunner](https://github.com/cbrnr)).
- Hide the sidebar by dragging its edge to the window's edge ([#46](https://github.com/cbrnr/kymo/pull/46) by [Clemens Brunner](https://github.com/cbrnr)).
- Mark the edge of a row whose trace has wholly left it above or below ([#34](https://github.com/cbrnr/kymo/pull/34) by [Clemens Brunner](https://github.com/cbrnr)).
- Show the values that rows of types without Remove Drift span at their left edge where rows are tall enough, or their middle value where it lies far from zero, and a dotted line at zero ([#34](https://github.com/cbrnr/kymo/pull/34) by [Clemens Brunner](https://github.com/cbrnr)).
- Show the time, channel and value of the sample under the pointer next to it while ⇧ (Shift) is held over the traces ([#27](https://github.com/cbrnr/kymo/pull/27) by [Clemens Brunner](https://github.com/cbrnr)).
- Limit the disk cache in Settings (5 GB by default, or unlimited), removing the overviews of the recordings used longest ago beyond it, keep them only until Kymo quits with Session, or keep overviews in memory and write nothing with Off ([#22](https://github.com/cbrnr/kymo/pull/22) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Open a channel's menu by right-clicking its name or trace, instead of marking it bad with a click on its name ([#45](https://github.com/cbrnr/kymo/pull/45) by [Clemens Brunner](https://github.com/cbrnr)).
- Show Clear above the recent recordings on the start screen as a button ([#44](https://github.com/cbrnr/kymo/pull/44) by [Clemens Brunner](https://github.com/cbrnr)).
- Shorten the home folder to ~ in the path in the sidebar ([#43](https://github.com/cbrnr/kymo/pull/43) by [Clemens Brunner](https://github.com/cbrnr)).
- Draw the time grid lines dotted, apart from annotation onsets and measurement edges ([#34](https://github.com/cbrnr/kymo/pull/34) by [Clemens Brunner](https://github.com/cbrnr)).
- Replace Remove DC (View menu, status line chip and ⌘D) with Remove Drift for each channel type, set in the type's menu in the sidebar or in the Channel Types window; other types are centered on their mean over the whole recording instead of 0, so they stay in their rows and still while zooming ([#34](https://github.com/cbrnr/kymo/pull/34) by [Clemens Brunner](https://github.com/cbrnr)).
- Show respiration channels with their absolute values by default, centered on the whole recording, instead of removing drift ([#34](https://github.com/cbrnr/kymo/pull/34) by [Clemens Brunner](https://github.com/cbrnr)).
- Scroll the traces smoothly to a channel, type or stream clicked in the sidebar ([#32](https://github.com/cbrnr/kymo/pull/32) by [Clemens Brunner](https://github.com/cbrnr)).
- Animate rows when channels are shown or hidden: a hidden channel's row folds shut while the others slide into its place, with annotations and scale bars following (Settings → Animations) ([#32](https://github.com/cbrnr/kymo/pull/32) by [Clemens Brunner](https://github.com/cbrnr)).
- Scroll the traces to a channel when its name in the sidebar is clicked without selecting it, which a click elsewhere on its row (or with ⌘ or ⇧) still does ([#33](https://github.com/cbrnr/kymo/pull/33) by [Clemens Brunner](https://github.com/cbrnr)).
- Name the channel next to its values in a measurement's details in the status line, after the times, as everywhere else ([#27](https://github.com/cbrnr/kymo/pull/27) by [Clemens Brunner](https://github.com/cbrnr)).
- Show the minimap by default ([#26](https://github.com/cbrnr/kymo/pull/26) by [Clemens Brunner](https://github.com/cbrnr)).
- Show the recent recordings on the start screen, opened with a click, instead of the file dialog when Kymo starts without a recording ([#25](https://github.com/cbrnr/kymo/pull/25) by [Clemens Brunner](https://github.com/cbrnr)).
- Show the reader's warnings in the sidebar in the warning color instead of with a warning sign, as Settings shows its warning ([#22](https://github.com/cbrnr/kymo/pull/22) by [Clemens Brunner](https://github.com/cbrnr)).
- Rework channel selection in the sidebar, with a bar below the list that acts on the selected channels ([#16](https://github.com/cbrnr/kymo/pull/16) by [Clemens Brunner](https://github.com/cbrnr)).
- Give windows and dialogs the same, roomier padding on all four sides, and the update, unsaved changes and notice dialogs a title bar like the other windows ([#20](https://github.com/cbrnr/kymo/pull/20) by [Clemens Brunner](https://github.com/cbrnr)).
- Make scrollbars slimmer, widening them on hover ([#24](https://github.com/cbrnr/kymo/pull/24) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Keep numbers from shifting sideways as they change with System Font on macOS ([#48](https://github.com/cbrnr/kymo/pull/48) by [Clemens Brunner](https://github.com/cbrnr)).
- Keep the end of the shown time range in the status line in place when its times gain a digit ([#48](https://github.com/cbrnr/kymo/pull/48) by [Clemens Brunner](https://github.com/cbrnr)).
- Start a measurement as soon as the mouse button is pressed instead of after the pointer has moved a few points ([#27](https://github.com/cbrnr/kymo/pull/27) by [Clemens Brunner](https://github.com/cbrnr)).
- Stop the channel names column from being dragged wider than its longest name needs ([#15](https://github.com/cbrnr/kymo/pull/15) by [Clemens Brunner](https://github.com/cbrnr)).
- Stop offering to drag the channel names column's edge where it can't move, and point its cursor only the way it can go at either limit ([#19](https://github.com/cbrnr/kymo/pull/19) by [Clemens Brunner](https://github.com/cbrnr)).
- Fix the channel list's scrollbar showing only under the pointer in the light theme ([#24](https://github.com/cbrnr/kymo/pull/24) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.2.0] · 2026-11-25
### ✨ Added
- Add a minimap below the traces (View → Show Minimap) that shows the annotations of the whole recording and where the window is ([#11](https://github.com/cbrnr/kymo/pull/11) by [Clemens Brunner](https://github.com/cbrnr)).
- Add a row per channel to the minimap that shows where the signals are large, flat or missing, with channel annotations in their rows and the window spanning the channels on screen ([#12](https://github.com/cbrnr/kymo/pull/12) by [Clemens Brunner](https://github.com/cbrnr)).

### 🌀 Changed
- Raise the interface's contrast in both themes, draw text closer to how macOS does, and color selections in the system's accent color ([#8](https://github.com/cbrnr/kymo/pull/8) by [Clemens Brunner](https://github.com/cbrnr)).
- Use the system font by default on macOS and Windows ([#8](https://github.com/cbrnr/kymo/pull/8) by [Clemens Brunner](https://github.com/cbrnr)).
- Set the tile cache and GPU memory in Settings from a menu of sizes, and the default window in a field with a stepper ([#9](https://github.com/cbrnr/kymo/pull/9) by [Clemens Brunner](https://github.com/cbrnr)).
- Open dialogs in the middle of the main window, with smaller titles and shadows on all sides ([#10](https://github.com/cbrnr/kymo/pull/10) by [Clemens Brunner](https://github.com/cbrnr)).

### 🔧 Fixed
- Fix the System theme staying dark on macOS after switching between Light and Dark ([#8](https://github.com/cbrnr/kymo/pull/8) by [Clemens Brunner](https://github.com/cbrnr)).

## [0.1.0] · 2026-11-23
### ✨ Added
- Add a viewer for large EEG and MEG recordings that opens them almost instantly, scrolls and zooms smoothly on the GPU, keeps every peak visible, and uses little memory regardless of file size.
- Add support for EDF/EDF+, BDF/BDF+, BrainVision, BVRF, EEGLAB, FIFF, GDF and XDF files, including mixed sampling rates, gaps, XDF streams and BVRF participants.
- Add navigation with trackpad, mouse wheel and keyboard, a value readout on hover, a recent files list, opening recordings dropped on the window or, on macOS, from Finder, a Recording Info window, and `kymo --info` to summarize a recording in the terminal.
- Add channel types with a color, DC removal and scale per type, scaling of single channels, bad channels, and saving and loading channel types and bad channels as a BIDS `channels.tsv` file.
- Add measuring time, frequency and peak-to-peak amplitude by dragging across the traces with ⇧ held down.
- Add annotations and stim channel events, an annotation editing mode with undo and redo, and saving and loading annotations as BIDS events files or MNE-Python annotation CSV files.
- Add light and dark themes, custom colors, native menus and keyboard shortcuts, settings saved between sessions, and clearing the disk cache from Settings.
- Add checking for a newer release on GitHub at startup (at most once a day, can be turned off in Settings) and with Check for Updates….
- Add standalone builds for macOS (Apple silicon, a signed and notarized app in a disk image), Windows (x86_64, an installer) and Linux (x86_64 and arm64, an AUR package and an archive), with an app icon.
