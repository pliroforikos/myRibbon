#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod i18n;
mod icons;
mod updater;
mod win_shell;

use app::RibbonApp;
use config::AppConfig;
use egui::{FontData, FontDefinitions, FontFamily, ViewportBuilder, WindowLevel};
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    // Scrub inherited IDE/Electron variables (especially ELECTRON_RUN_AS_NODE=1)
    // so launching Electron apps (e.g. EduHTML Studio, VS Code, etc.) always opens their GUI!
    for key in [
        "ELECTRON_RUN_AS_NODE",
        "CHROME_CRASHPAD_PIPE_NAME",
        "VSCODE_IPC_HOOK",
        "VSCODE_PID",
        "VSCODE_CWD",
        "VSCODE_ESM_ENTRYPOINT",
        "VSCODE_CODE_CACHE_PATH",
        "VSCODE_CRASH_REPORTER_PROCESS_TYPE",
        "VSCODE_HANDLES_UNCAUGHT_ERRORS",
        "VSCODE_NLS_CONFIG",
    ] {
        // SAFETY: Called at the very beginning of main() before any threads are spawned.
        unsafe { std::env::remove_var(key) };
    }

    let cfg = AppConfig::load();
    let initial_size = RibbonApp::initial_window_size(&cfg);
    let initial_pos = RibbonApp::initial_window_position(&cfg);
    let level = if cfg.always_on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    };

    let viewport = ViewportBuilder::default()
        .with_title("myRibbon")
        .with_inner_size(initial_size)
        .with_position(initial_pos)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_drag_and_drop(false)
        .with_window_level(level)
        .with_icon(icons::generate_window_icon());

    let mut native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    // On Linux (e.g. Ubuntu GNOME Wayland), native Wayland xdg-shell ignores
    // window positioning (`OuterPosition`) and `AlwaysOnTop`, spawning docks in
    // the center of the screen. Prefer X11/XWayland when `DISPLAY` AND
    // `libxkbcommon-x11.so` are available (keeping `WAYLAND_DISPLAY` intact for
    // launched child apps), falling back cleanly to Wayland if `libxkbcommon-x11`
    // is missing or `MY_RIBBON_WAYLAND=1` is set.
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11 as _;
        let has_display = std::env::var("DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let force_wayland = std::env::var("MY_RIBBON_WAYLAND")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if has_display && !force_wayland && has_libxkbcommon_x11() {
            native_options.event_loop_builder = Some(Box::new(|builder| {
                builder.with_x11();
            }));
        }
    }

    let _ = &mut native_options;

    eframe::run_native(
        "myRibbon",
        native_options,
        Box::new(move |cc| {
            configure_fonts(&cc.egui_ctx);
            #[cfg(windows)]
            {
                use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                if let Ok(wh) = cc.window_handle() {
                    if let RawWindowHandle::Win32(h) = wh.as_raw() {
                        win_shell::install_native_drop_target(h.hwnd.get(), cc.egui_ctx.clone());
                    }
                }
            }
            Ok(Box::new(RibbonApp::new(cfg)))
        }),
    )
}

#[cfg(target_os = "linux")]
fn has_libxkbcommon_x11() -> bool {
    for dir in [
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/lib/x86_64-linux-gnu",
        "/lib64",
        "/lib",
    ] {
        let p = std::path::Path::new(dir);
        if p.join("libxkbcommon-x11.so.0").exists() || p.join("libxkbcommon-x11.so").exists() {
            return true;
        }
    }
    std::process::Command::new("ldconfig")
        .arg("-p")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("libxkbcommon-x11.so"))
        .unwrap_or(false)
}

/// Load a system UI font with full Greek + Latin + symbols support.
fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    #[cfg(windows)]
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
    ];

    #[cfg(not(windows))]
    let candidates = [
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
    ];

    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "system_ui".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
                prop.insert(0, "system_ui".to_owned());
            }
            if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
                mono.push("system_ui".to_owned());
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}
