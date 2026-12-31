<p align="center">
  <img src="assets/myRibbon.png" width="88" alt="myRibbon icon" />
</p>

<h1 align="center">myRibbon</h1>

<p align="center">
  A lightweight, macOS/iMac-style customizable application launcher dock for <strong>Windows</strong> and <strong>Linux</strong>, built in <strong>Rust</strong> (<code>eframe</code> / <code>egui</code>).
</p>

<p align="center">
  <img src="assets/screenshot.png" alt="myRibbon Screenshot" width="760" />
</p>

## Features
- **macOS-style semi-transparent dock** with rounded corners, hover magnification wave, and smooth parabolic launch bounce until the target app opens.
- **Dockable to any screen edge** (`Top`, `Bottom`, `Left`, `Right`) — drag the 6-dot handle to any screen edge or choose in Settings; automatically switches between horizontal and vertical layouts.
- **Right-Click Context Menu**:
  - **Windows**: Authentic Windows Explorer context menu (`IContextMenu` / `IContextMenu2` / `IContextMenu3` — Open, Run as administrator, Open file location, Properties, etc.).
  - **Linux**: Desktop action menu (Open, Open folder, Copy path, Edit).
- **Built-in Icon & App Manager**: Add/edit/reorder/remove applications (`.exe`, `.lnk`, `.desktop`, `.AppImage`, scripts, etc.), auto-extract native icons (including PNG & SVG Freedesktop icon themes on Linux), pick custom icons, or drag-and-drop directly onto the dock.
- **Customizable Themes & Sizes**: Dark and Light modes, custom RGBA colors, background opacity slider, and resizable icons (`28 px` – `96 px`, or `Ctrl` + scroll wheel).
- **Quick Window Controls (Gear Fan Menu)**: A sleek collapsible gear button at the far right expands Settings, Pin Always-on-Top, Minimize, and Close in a smooth radial fan arc.
- **App Grouping**: Organize icons into clean groups separated by subtle macOS-style vertical (or horizontal) hairline dividers.
- **Smart Drag & Drop**: Dropping shortcuts (even chained `.lnk` → `.lnk` → `.exe`) automatically resolves and links the final target executable.
- **Bilingual UI (Greek & English)**: Automatically starts in Greek on Greek Windows/Linux and in English on all other systems, with live language switching in Settings.
- **Automatic Updates**: Automatically checks GitHub Releases on startup, displays a subtle badge on the gear icon when a new version is out, and supports 1-click download & seamless upgrade.
- **Auto-Discovery**: Starts by automatically detecting pinned Windows Taskbar shortcuts (or common desktop apps on Linux).

## User Manual / Εγχειρίδιο Χρήσης
- **Markdown**: [docs/USER_MANUAL.md](docs/USER_MANUAL.md)
- **PDF**: [docs/myRibbon_User_Manual.pdf](docs/myRibbon_User_Manual.pdf)

## Installation

### Windows
Download and run `myRibbon-Setup-0.2.2.exe` from [Releases](https://github.com/pliroforikos/myRibbon/releases).

### Linux (Debian / Ubuntu / Mint / Pop!_OS)
Download `myRibbon_0.2.2_amd64.deb` from [Releases](https://github.com/pliroforikos/myRibbon/releases) and install:

```bash
sudo apt install ./myRibbon_0.2.2_amd64.deb
```

### Linux (Any Distribution — Portable `.tar.gz`)
Download `myRibbon-linux-x86_64-0.2.2.tar.gz` from [Releases](https://github.com/pliroforikos/myRibbon/releases):

```bash
tar -xzf myRibbon-linux-x86_64-0.2.2.tar.gz
cd myRibbon-linux-x86_64-0.2.2
./install.sh            # or ./install.sh --autostart
```

## Build from Source

```bash
cargo build --release
```
