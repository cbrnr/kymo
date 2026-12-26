# Kymo

Kymo is a cross-platform, highly optimized, blazingly fast viewer for EEG and MEG recordings. It opens huge recordings almost instantly and supports smooth scrolling and zooming while using very little memory, regardless of file size.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="kymo-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="kymo-light.png">
  <img alt="Kymo" src="kymo-light.png">
</picture>

Kymo is named after the kymograph, a rotating drum used to record physiological signals in the 19th century.

> Kymo is under active development. It runs as a standalone viewer on macOS, Windows, and Linux; integration with [MNE-Python](https://mne.tools) and [MNELAB](https://github.com/cbrnr/mnelab) is planned (see the [roadmap](#roadmap)).

## Why Kymo?

- **Recordings open almost instantly.** The first view appears in under a second while Kymo builds an overview of the entire recording in the background. It caches this overview, so subsequent openings are even faster.
- **Scrolling and zooming stay smooth.** Kymo maintains 60 frames per second or more, whether displaying just a few samples or an entire recording. If some data is not ready yet, it shows a coarser version until the detail is available.
- **Memory use stays low.** Kymo reads only the data needed for the current view, keeping memory use low even for recordings with tens of gigabytes of data.
- **Every peak remains visible.** Each pixel represents the minimum and maximum of all samples it covers, ensuring that spikes and artifacts remain visible even when zoomed out.
- **Rendering uses the GPU.** Kymo uses Metal, DirectX 12, or Vulkan to accelerate rendering, keeping the interface responsive even with large recordings and many channels.

### Benchmarks

The following table compares Kymo with [MNE-Qt-Browser](https://github.com/mne-tools/mne-qt-browser), the default browser in MNE-Python. All measurements were taken on the same MacBook Pro with an M2 Pro chip and 32 GB of RAM.

| Recording | Viewer | Frame time while scrolling (p99) | Zoom out to the whole recording | Peak memory |
| --- | --- | --- | --- | --- |
| 64 channels, 1 h, EDF | **Kymo** | **10 ms** | **8 ms per step** | **125 MB** |
| | MNE-Qt-Browser | 16 ms to 2.5 s | 2.8 s per step | 7.7 GB |
| 306 channels, 1 h, EDF | **Kymo** | **9 ms** | **8 ms per step** | **158 MB** |
| | MNE-Qt-Browser | 22 ms to 4.3 s | 4.6 s per step | 13.9 GB |
| 256 channels, 8 h, BDF (45 GB) | **Kymo** | **11 ms** | **31 ms per step** | **280 MB** |
| | MNE-Qt-Browser | did not finish | stopped after 10 min | 67.6 GB |

The benchmarks reflect files that have been opened previously. On first opening, scrolling is just as fast, but the zoomed-out view gradually fills in as Kymo builds the overview.

## Features

The following sections show keyboard shortcuts for macOS. On Windows and Linux, <kbd>Ctrl</kbd> replaces <kbd>⌘</kbd>, <kbd>Alt</kbd> replaces <kbd>⌥</kbd>, and <kbd>Shift</kbd> replaces <kbd>⇧</kbd>. All shortcuts are listed under [Keyboard shortcuts](#keyboard-shortcuts).

### Supported file formats

| Format | Files |
| --- | --- |
| EDF, EDF+, BDF, BDF+ (continuous and discontinuous) | `.edf`, `.bdf` |
| BV (BrainVision) | `.vhdr` with `.eeg` and `.vmrk` |
| BVRF (BrainVision Recording Format) | `.bvrh` with `.bvrd` and `.bvrm` |
| EEGLAB | `.set`, with or without `.fdt` |
| FIFF (Neuromag/MEGIN) | `.fif` |
| GDF | `.gdf` |
| XDF | `.xdf` |

- Kymo identifies the format from the file contents instead of the extension. Opening any file of a recording set (for example, a BrainVision `.eeg` file) opens the entire recording.
- Channels can have different sampling rates. Gaps in a recording are shown as empty space.
- XDF streams are synchronized and dejittered as in [PyXDF](https://github.com/xdf-modules/pyxdf). Marker streams are shown as annotations.
- BVRF recordings with multiple participants group each participant's channels and markers separately.
- All readers are checked against [MNE-Python](https://mne.tools), [PyXDF](https://github.com/xdf-modules/pyxdf), and [PyBVRF](https://github.com/cbrnr/pybvrf).
- Kymo never modifies the recording files.

### Navigation

- Scroll and zoom with the trackpad, mouse wheel, or keyboard. Jump to the beginning or end, go to a specific time, or fit the entire recording on the screen.
- Play a recording with <kbd>Space</kbd> (**Go → Play**): the traces scroll by themselves, in real time or up to 50 times faster (**Go → Playback Speed**, which Kymo remembers). You can zoom, scale, and move through the recording meanwhile. The status line shows the speed; click it to pause.
- The drum beside the minimap, after the [kymograph](https://en.wikipedia.org/wiki/Kymograph) that gave Kymo its name, shows the part of the minimap around the current position and turns as you move through the recording. Click it to play or pause, drag or flick it to move, and right-click it to choose the speed.
- Show times of day instead of times from the start (**View → Show Clock Time**), for example 23:15:30 in an overnight recording, with the date once it runs past midnight. **Go → Go to Time** then takes a time of day, or a time from the start after +.
- Move through the channels and choose how many to display at once.
- Hover over a trace to see its value at that point in the status line.
- Open recordings from the file manager (**Open With**, or a double-click once Kymo is the default app for a file type), the command line, the **File** menu, the recent files list, or by dragging them onto the window (currently not supported on Linux using Wayland). Opening a recording while another one is open replaces it, after asking about unsaved annotations.
- The minimap, shown by default (**View → Show Minimap**), is a strip below the traces, in place of the time scrollbar, that shows the whole recording: its annotations, a row per channel that shows where the signal is large (bright), flat (dark), or missing (empty), and the part on screen. Click or drag it to move there, drag its top edge to make it taller and right-click it to reset its height or hide it.
- **File → Recording Info** shows the recording's header fields, start time, duration, sampling rates, streams, and channel groups.

### Channels and scaling

- The sidebar lists channels grouped by type (and by stream or participant for XDF and BVRF). It supports collapsing groups (<kbd>⌥</kbd>-click an arrow to collapse or expand all of them) and showing or hiding individual channels or entire groups. Click a channel's name to scroll the traces to it. Drag the sidebar's edge to the window's edge to hide it, and bring it back with **View → Show Sidebar** or, on macOS, the sidebar button at the window's top.
- Select channels as in any list (click, <kbd>⌘</kbd>-click, or <kbd>⇧</kbd>-click), all of them with <kbd>⌘A</kbd>, or a type's channels from its menu. While channels are selected, a bar below the list marks, retypes, or scales them at once.
- Each channel has a menu: right-click its name or trace, or click **⋯** at the end of its row in the sidebar. It marks the channel as bad (or good again), changes its type, or returns it to its type's scale. Bad channels say **Bad** in the sidebar, and bad marks can be undone. Channels the recording already marks as bad are recognized.
- Channel types are names, not a fixed list. Kymo recognizes common types (including those of MNE-Python, BIDS, and EDF+) and keeps any other type names found in the recording.
- Change the type of a channel from its menu, or of the selected channels from the bar below the list: choose an existing type, enter a new name, or select **From File** to restore the types stored in the recording.
- Each channel type has its own color, Remove Offset setting, and scale, set in the sidebar or in the **Channel Types** window. Kymo remembers these settings by type name across recordings.
- Save and load channel types and bad channels to/from a [BIDS](https://bids.neuroimaging.io) `channels.tsv` file.
- Channels of the same type and unit share an amplitude scale. Use **Auto Scale** to fit the scales to the current view, or set them manually. Trigger (stim) channels are each fitted to their largest code in view, but open at a scale where every code is visible (larger ones are cut off at the row's edge). Scale bars and values use a suitable unit (for example, 2 mV instead of 2000 µV). Rows of types without Remove Offset show the values they span at their left edge when tall enough (or their middle value, for channels far from zero), and a dotted line at zero. A marker at a row's top or bottom edge shows where its trace went when all of it lies outside the row.
- **View → Paper Scale** (or the ruler in the toolbar) fixes the scale on screen, as on paper: amplitudes per millimeter (for example, 7 µV/mm) and time as a paper speed (for example, 30 mm/s). A larger window then shows more, not larger. Turned on, it starts at the standards: each type's sensitivity from the **Channel Types** window (EEG 7 µV/mm and ECG 100 µV/mm by default) and the paper speed (30 mm/s by default, set in **Settings → Paper Scale**). Types without a standard, such as misc, keep their height; **Default Scale** fits them to the view. Turned off, it returns to the window length and scales from before. Scaling steps through 1, 1.5, 2, 3, 5, and 7 times powers of ten per millimeter, and zooming through paper speeds of 10, 15, 20, 30, and 60 mm/s (and their powers of ten). **Default Scale** and **Default Window** return to the standards. The status line shows the scale, and whether the screen is calibrated; clicking it opens **Calibrate Screen**.
- Kymo takes the screen's size from the system where it can (macOS, and Linux from the monitor's EDID), otherwise it assumes 96 pixels per inch. For exact millimeters, calibrate each screen with **Settings → Calibrate Screen**: enter its width, or match a ruler or a credit card drawn there with a real one, and press **OK** (also to confirm a width that is already right). **Reset** forgets the calibration.
- Scale a single channel by <kbd>⌥⇧⌘</kbd>-scrolling or -pinching over its trace, or the selected channels with <kbd>⌥⇧⌘+</kbd> and <kbd>⌥⇧⌘−</kbd>. A ↕ next to the channel name marks it; click it to return to the type's scale.
- **View → Apply Filters** (or the toolbar) shows the channels filtered, without changing the file. **View → Filters…** sets a high-pass and a low-pass cutoff per channel type (for example, 0.5 to 40 Hz for EEG), which Kymo remembers. They are the same kind of filter as in MNE-Python's `raw.plot()` (Butterworth, order 4, applied forward and backward), so nothing shifts in time. Trigger channels are never filtered. A high-pass also removes offsets, so it takes over from **Remove Offset** while it is on. Filters are off for every recording you open, and the status line shows the cutoffs while they are on. The minimap follows once the whole recording is filtered.
- Each trace is centered in its row, however large its offset. Types set to **Remove Offset** (by default brain and other body potentials such as EEG, MEG, EOG, ECG, and EMG) are centered on their mean over the window, and values are read from it, so offsets are gone. All other types, such as respiration, temperature, or oxygen saturation, are centered on their mean over the whole recording, so they stay still while you scroll or zoom, and their values read as they are. Change it for a type in its menu in the sidebar.

### Measuring

- Hold <kbd>⇧</kbd> over the traces to see the value of the sample under the pointer next to it, and drag to measure between two points. The label shows the time difference, the corresponding frequency, and the peak-to-peak amplitude of the channel in between, accurate at any zoom level.
- The status line shows both endpoints' times and values and the number of samples between them.

### Annotations and events

- Annotations from a recording appear as colored bands and lines. Use the legend to show, hide, or recolor them by description.
- Kymo detects events in trigger (stim) channels.
- In annotation editing mode, drag to create an annotation, then move, resize, rename, merge, or delete it, with undo and redo.
- Save annotations as a BIDS events file (`.tsv`), or load them from one or from an MNE-Python annotations CSV file.

### Look and feel

- Choose a light or dark theme, or follow the system setting; selections take the system's accent color.
- Choose custom colors for channel types and annotations.
- Choose how wide traces are drawn (**Settings → Traces**: Thin, Medium, or Thick) and whether changes such as hiding channels animate (**Settings → Animations**).
- Show or hide the sidebar, status bar, scale bars, and minimap in the **View** menu.
- On Windows and Linux, the menus are under the menu button (☰) at the left end of the toolbar, or <kbd>F10</kbd>; **View → Show Menu Bar** shows the menu bar instead.
- Kymo uses native menus and standard keyboard shortcuts on each platform; **Help → Keyboard Shortcuts** (<kbd>⌘/</kbd>) lists them all, as does the [table below](#keyboard-shortcuts).
- Settings are saved between sessions.
- **Settings → Disk Cache** limits how much disk space the cached overviews take (5 GB by default, or **Unlimited**): beyond it, those of the recordings used longest ago are removed. **Session** keeps them only until Kymo quits. **Off** writes nothing to disk, for recordings that shouldn't leave traces on the computer: overviews are kept in memory instead, which then grows with the recording (about 10% of its size, and more with filters on; Settings shows how much for the open one). It also shows how much space they take, and **Clear** removes them (they are rebuilt when a recording is opened again; settings stay).
- At startup, at most once a day, Kymo asks GitHub whether a newer release is out and offers to open its download page. Turn this off in **Settings → Updates**; **Check for Updates…** (in the **Kymo** menu on macOS, the **Help** menu elsewhere) asks right away.

## Installation

Download Kymo for your platform from the [Releases](https://github.com/cbrnr/kymo/releases) page. Kymo needs a graphics driver that supports Metal (macOS), DirectX 12 (Windows, or Vulkan if DirectX 12 is missing), or Vulkan (Linux). The About window shows which graphics adapter Kymo uses.

### macOS

Kymo runs on Macs with Apple silicon and macOS 11 or later. Open `Kymo-<version>-macos-arm64.dmg` and drag **Kymo** to **Applications**. The app is signed and notarized, so it opens without warnings.

### Windows

Kymo runs on 64-bit Windows 10 and 11. Run `Kymo-<version>-windows-x86_64.exe`. By default, Kymo is installed for the current user only, which needs no administrator rights. Optionally, the installer creates a desktop shortcut and adds Kymo to `PATH`. Kymo appears under **Open With** for the recordings it reads, without becoming their default app.

The installer is not signed yet, so Microsoft Defender SmartScreen may warn about it the first time. Click **More info**, then **Run anyway**.

Uninstall Kymo from **Settings → Apps**. The uninstaller asks whether to also remove Kymo's settings and its cache of recording overviews (they are kept unless you choose to remove them).

### Linux

On Arch Linux and its derivatives, install the [`kymo-bin`](https://aur.archlinux.org/packages/kymo-bin) package from the AUR, which installs the prebuilt binary of a release (x86_64 and aarch64), for example with `yay -S kymo-bin` or `paru -S kymo-bin`. The [`kymo`](https://aur.archlinux.org/packages/kymo) package builds it from source instead.

On NixOS or with Nix, there is an unofficial [Nix flake](https://github.com/DerAndereJohannes/kymo-nix).

On other distributions, download `kymo-<version>-linux-x86_64.tar.gz` (or `-linux-arm64.tar.gz`), extract it, and run the included install script:

```sh
tar xzf kymo-<version>-linux-x86_64.tar.gz
cd kymo-<version>-linux-x86_64
./install.sh
```

This installs Kymo for the current user (no root needed): the executable in `~/.local/bin`, and a launcher entry, icons, and file types for recordings in `~/.local/share`, so file managers offer Kymo under **Open With**. `./install.sh --uninstall` removes them again. The executable needs glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36, or newer) and runs on Wayland and X11.

### Building from source

Building Kymo requires [Rust](https://rustup.rs) 1.95 or later and a C compiler. See [CONTRIBUTING.md](CONTRIBUTING.md) for platform-specific setup instructions.

```sh
git clone https://github.com/cbrnr/kymo.git
cd kymo
cargo build --release -p kymo
```

The executable is available at `target/release/kymo` (`kymo.exe` on Windows).

## Usage

```sh
kymo recording.bdf          # open a recording
kymo                        # start without a recording, listing the recent ones
kymo --info recording.fif   # print a recording summary without opening a window
```

On Linux, `kymo` works in a terminal if `~/.local/bin` is on your `PATH` (the install script tells you if it isn't). On Windows, it works if you chose **Add Kymo to PATH** during installation; since Kymo is a windowed program there, the terminal doesn't wait for it, so text it prints (such as `kymo --info`) appears after the next prompt (press Enter to get a fresh one).

On macOS, link the executable inside the app bundle to a folder on your `PATH`, for example `/usr/local/bin` (needs your password):

```sh
sudo mkdir -p /usr/local/bin
sudo ln -s /Applications/Kymo.app/Contents/MacOS/kymo /usr/local/bin/kymo
```

Or, without `sudo`, link it to `~/.local/bin` and add that folder to your `PATH`:

```sh
mkdir -p ~/.local/bin
ln -s /Applications/Kymo.app/Contents/MacOS/kymo ~/.local/bin/kymo
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zprofile   # then open a new terminal
```

## Keyboard shortcuts

**Help → Keyboard Shortcuts** (<kbd>⌘/</kbd> or <kbd>Ctrl+/</kbd>) shows this list in Kymo. Where a shortcut uses <kbd>+</kbd>, <kbd>=</kbd> works too, so it doesn't need <kbd>Shift</kbd> on keyboards where <kbd>+</kbd> does.

### Time

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| Back or forward a quarter window | <kbd>←</kbd> <kbd>→</kbd> | <kbd>Left</kbd> <kbd>Right</kbd> |
| Back or forward a window | <kbd>⌥←</kbd> <kbd>⌥→</kbd> | <kbd>Alt+Left</kbd> <kbd>Alt+Right</kbd> |
| Start of recording | <kbd>⌘←</kbd> or <kbd>Home</kbd> | <kbd>Ctrl+Left</kbd> or <kbd>Home</kbd> |
| End of recording | <kbd>⌘→</kbd> or <kbd>End</kbd> | <kbd>Ctrl+Right</kbd> or <kbd>End</kbd> |
| Go to time | <kbd>⌘G</kbd> | <kbd>Ctrl+G</kbd> |
| Play or pause | <kbd>Space</kbd> | <kbd>Space</kbd> |
| Zoom in | <kbd>⌘+</kbd> | <kbd>Ctrl++</kbd> |
| Zoom out | <kbd>⌘−</kbd> | <kbd>Ctrl+−</kbd> |
| Default window | <kbd>⌘0</kbd> | <kbd>Ctrl+0</kbd> |
| Fit the whole recording | <kbd>⌘9</kbd> | <kbd>Ctrl+9</kbd> |

### Channels and scaling

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| Channel up or down | <kbd>↑</kbd> <kbd>↓</kbd> | <kbd>Up</kbd> <kbd>Down</kbd> |
| Page of channels up | <kbd>⌥↑</kbd> or <kbd>Page Up</kbd> | <kbd>Alt+Up</kbd> or <kbd>Page Up</kbd> |
| Page of channels down | <kbd>⌥↓</kbd> or <kbd>Page Down</kbd> | <kbd>Alt+Down</kbd> or <kbd>Page Down</kbd> |
| First or last channels | <kbd>⌘↑</kbd> <kbd>⌘↓</kbd> | <kbd>Ctrl+Up</kbd> <kbd>Ctrl+Down</kbd> |
| More or fewer channels | <kbd>⇧⌘+</kbd> <kbd>⇧⌘−</kbd> | <kbd>Ctrl+Shift++</kbd> <kbd>Ctrl+Shift+−</kbd> |
| Select all channels | <kbd>⌘A</kbd> | <kbd>Ctrl+A</kbd> |
| Scale up or down | <kbd>⌥⌘+</kbd> <kbd>⌥⌘−</kbd> | <kbd>Ctrl+Alt++</kbd> <kbd>Ctrl+Alt+−</kbd> |
| Scale selected channels up or down | <kbd>⌥⇧⌘+</kbd> <kbd>⌥⇧⌘−</kbd> | <kbd>Ctrl+Alt+Shift++</kbd> <kbd>Ctrl+Alt+Shift+−</kbd> |
| Auto scale | <kbd>⌘R</kbd> | <kbd>Ctrl+R</kbd> |
| Default scale | <kbd>⌥⌘0</kbd> | <kbd>Ctrl+Alt+0</kbd> |
| Apply filters (on or off) | <kbd>⌘D</kbd> | <kbd>Ctrl+D</kbd> |
| Set the filters | <kbd>⇧⌘D</kbd> | <kbd>Ctrl+Shift+D</kbd> |

### Annotations

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| Edit annotations (on or off) | <kbd>⌘E</kbd> | <kbd>Ctrl+E</kbd> |
| Delete the selected annotation | <kbd>⌫</kbd> or <kbd>⌦</kbd> | <kbd>Backspace</kbd> or <kbd>Delete</kbd> |
| Undo | <kbd>⌘Z</kbd> | <kbd>Ctrl+Z</kbd> |
| Redo | <kbd>⇧⌘Z</kbd> or <kbd>⌘Y</kbd> | <kbd>Ctrl+Shift+Z</kbd> or <kbd>Ctrl+Y</kbd> |
| Save annotations | <kbd>⌘S</kbd> | <kbd>Ctrl+S</kbd> |
| Cancel a drag, clear the measurement or selection, or leave full screen (macOS 26 and later) | <kbd>Esc</kbd> | <kbd>Esc</kbd> |

### Files and windows

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| Open a recording | <kbd>⌘O</kbd> | <kbd>Ctrl+O</kbd> |
| Close the recording | <kbd>⌘W</kbd> | <kbd>Ctrl+W</kbd> |
| Recording info | <kbd>⌘I</kbd> | <kbd>Ctrl+I</kbd> |
| Settings | <kbd>⌘,</kbd> | <kbd>Ctrl+,</kbd> |
| Keyboard shortcuts | <kbd>⌘/</kbd> | <kbd>Ctrl+/</kbd> |
| Open the menu (while the menu bar is hidden) | | <kbd>F10</kbd> |
| Quit | <kbd>⌘Q</kbd> | <kbd>Ctrl+Q</kbd> |

### Trackpad and mouse

On Windows and Linux, use <kbd>Ctrl</kbd>, <kbd>Alt</kbd>, and <kbd>Shift</kbd> in place of <kbd>⌘</kbd>, <kbd>⌥</kbd>, and <kbd>⇧</kbd>.

| Action | Gesture |
| --- | --- |
| Pan time | Scroll sideways, <kbd>⇧</kbd>-scroll a mouse wheel, or drag the traces |
| Scroll channels | Scroll up or down |
| Zoom time around the pointer | Pinch, or <kbd>⌘</kbd>-scroll |
| More or fewer channels | <kbd>⇧⌘</kbd>-scroll or -pinch |
| Scale amplitudes | <kbd>⌥</kbd>- or <kbd>⌥⌘</kbd>-scroll or -pinch |
| Scale one channel (or the selected ones) | <kbd>⌥⇧⌘</kbd>-scroll or -pinch over its trace |
| Show the value under the pointer | Hold <kbd>⇧</kbd> over the traces |
| Measure time and values | <kbd>⇧</kbd>-drag across the traces |
| Create an annotation | Drag across the traces while editing annotations |
| Select, move, or resize an annotation | Click it, drag it, or drag one of its edges while editing annotations |
| Open a channel's menu (bad, type, scale) | Right-click its name or trace |
| Go to a channel | Click its name in the sidebar |
| Collapse or expand all groups | <kbd>⌥</kbd>-click a group's arrow in the sidebar |
| Hide the sidebar | Drag its edge to the window's edge |
| Move to another part of the recording | Click or drag the minimap |
| Resize the minimap | Drag its top edge |
| Minimap options | Right-click the minimap |
| Play or pause | Click the drum beside the minimap |
| Move in small steps | Drag the drum |
| Playback speed | Right-click the drum |

## Roadmap

- **Python package:** Install with `pip install kymo` and use `kymo.plot(raw)` to view any MNE-Python `Raw` object, with bad channels and annotations passed back to Python.
- **MNE-Python backend:** Open Kymo directly from `raw.plot()`.
- **MNELAB:** Use Kymo as the signal viewer in MNELAB.
- **More:** Additional file formats, re-referencing, and names for event codes.

## Contributing

Contributions are welcome! [CONTRIBUTING.md](CONTRIBUTING.md) explains how to set up your development environment, build Kymo, and run the checks, and gives an overview of the architecture.

## License

Kymo is licensed under the [BSD 3-Clause License](LICENSE).
