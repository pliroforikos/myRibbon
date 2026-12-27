# myRibbon

A lightweight, macOS/iMac-style customizable application launcher dock for Windows, built in **Rust** (`eframe` / `egui` + Win32 Shell API).

## Features
- **macOS-style semi-transparent dock** with rounded corners, hover magnification wave, and smooth parabolic launch bounce until the target app opens.
- **Dockable to any screen edge** (`Top`, `Bottom`, `Left`, `Right`) — drag the 6-dot handle to any screen edge or choose in Settings; automatically switches between horizontal and vertical layouts.
- **Native Windows Explorer Right-Click Menu** (`IContextMenu` / `IContextMenu2` / `IContextMenu3`) on every icon (Open, Run as administrator, Open file location, Properties, etc.).
- **Built-in Icon & App Manager**: Add/edit/reorder/remove applications (`.exe`, `.lnk`, `.bat`, `.url`, etc.), pick custom icons (`.png`, `.ico`, `.jpg`), or drag-and-drop shortcuts directly onto the dock.
- **Customizable Themes & Sizes**: Dark and Light modes, custom RGBA colors, background opacity slider, and resizable icons (`28 px` – `96 px`, or `Ctrl` + scroll wheel).
- **Quick Window Controls**: Settings & Icons, Pin Always-on-Top, Minimize, and Close.

## Build from Source

```powershell
cargo build --release
```

The executable is built at `target\release\my_ribbon.exe`.

## Build Windows Setup Installer (Inno Setup 6)

```powershell
cargo build --release
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer\myRibbon.iss
```

This generates `dist\myRibbon-Setup-0.1.0.exe`.
