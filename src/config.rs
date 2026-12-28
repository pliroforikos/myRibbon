use crate::i18n::{self, Language};
use serde::{Deserialize, Serialize};
use std::fs;
#[cfg(not(windows))]
use std::path::Path;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockEdge {
    Bottom,
    Top,
    Left,
    Right,
}

impl DockEdge {
    pub fn is_horizontal(self) -> bool {
        matches!(self, DockEdge::Bottom | DockEdge::Top)
    }

    pub fn label(self, lang: Language) -> &'static str {
        let s = i18n::tr(lang);
        match self {
            DockEdge::Bottom => s.edge_bottom,
            DockEdge::Top => s.edge_top,
            DockEdge::Left => s.edge_left,
            DockEdge::Right => s.edge_right,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePalette {
    /// Main frosted dock pill background RGBA
    pub dock_bg: [u8; 4],
    /// Crisp specular inner/outer border RGBA
    pub dock_border: [u8; 4],
    /// Accent color (active pin button, highlights, active tab)
    pub accent: [u8; 4],
    /// Control icons color (edit, settings, pin, minimize, close)
    pub control_icon: [u8; 4],
    /// Hover background for control buttons
    pub control_hover: [u8; 4],
    /// Tooltip pill background RGBA
    pub tooltip_bg: [u8; 4],
    /// Tooltip text RGBA
    pub tooltip_text: [u8; 4],
}

impl ThemePalette {
    pub fn default_dark() -> Self {
        Self {
            dock_bg: [24, 28, 36, 138],
            dock_border: [0, 0, 0, 0],
            accent: [10, 132, 255, 255],
            control_icon: [236, 240, 248, 235],
            control_hover: [255, 255, 255, 36],
            tooltip_bg: [20, 24, 32, 210],
            tooltip_text: [246, 248, 252, 255],
        }
    }

    pub fn default_light() -> Self {
        Self {
            dock_bg: [245, 248, 255, 148],
            dock_border: [0, 0, 0, 0],
            accent: [0, 122, 255, 255],
            control_icon: [40, 44, 54, 235],
            control_hover: [0, 0, 0, 22],
            tooltip_bg: [250, 252, 255, 220],
            tooltip_text: [26, 28, 36, 255],
        }
    }

    pub fn midnight_blue() -> Self {
        Self {
            dock_bg: [16, 27, 52, 142],
            dock_border: [0, 0, 0, 0],
            accent: [56, 189, 248, 255],
            control_icon: [224, 238, 255, 240],
            control_hover: [120, 175, 255, 42],
            tooltip_bg: [12, 20, 40, 215],
            tooltip_text: [235, 245, 255, 255],
        }
    }

    pub fn emerald_glass() -> Self {
        Self {
            dock_bg: [18, 42, 38, 142],
            dock_border: [0, 0, 0, 0],
            accent: [16, 185, 129, 255],
            control_icon: [226, 252, 242, 240],
            control_hover: [110, 231, 183, 38],
            tooltip_bg: [14, 34, 30, 215],
            tooltip_text: [236, 253, 245, 255],
        }
    }

    pub fn warm_sand_light() -> Self {
        Self {
            dock_bg: [250, 244, 235, 152],
            dock_border: [0, 0, 0, 0],
            accent: [217, 119, 6, 255],
            control_icon: [68, 54, 40, 235],
            control_hover: [120, 80, 40, 24],
            tooltip_bg: [255, 250, 244, 220],
            tooltip_text: [52, 40, 28, 255],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub id: u64,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub custom_icon_path: Option<String>,
    /// When true, renders a subtle macOS-style vertical (or horizontal) group divider line.
    #[serde(default)]
    pub is_separator: bool,
}

fn default_language() -> Language {
    i18n::detect_system_language()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub apps: Vec<AppEntry>,
    pub edge: DockEdge,
    pub icon_size: f32,
    pub magnification: f32,
    pub corner_radius: f32,
    pub margin_from_edge: f32,
    pub theme_mode: ThemeMode,
    pub dark_palette: ThemePalette,
    pub light_palette: ThemePalette,
    pub always_on_top: bool,
    pub show_labels_on_hover: bool,
    #[serde(default = "default_language")]
    pub language: Language,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    pub next_id: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        let initial_apps = default_initial_apps();
        let next_id = initial_apps.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        Self {
            apps: initial_apps,
            edge: DockEdge::Bottom,
            icon_size: 52.0,
            magnification: 1.28,
            corner_radius: 22.0,
            margin_from_edge: 10.0,
            theme_mode: ThemeMode::Dark,
            dark_palette: ThemePalette::default_dark(),
            light_palette: ThemePalette::default_light(),
            always_on_top: true,
            show_labels_on_hover: true,
            language: default_language(),
            auto_check_updates: true,
            next_id,
        }
    }
}

impl AppConfig {
    pub fn active_palette(&self) -> &ThemePalette {
        match self.theme_mode {
            ThemeMode::Dark => &self.dark_palette,
            ThemeMode::Light => &self.light_palette,
        }
    }

    pub fn active_palette_mut(&mut self) -> &mut ThemePalette {
        match self.theme_mode {
            ThemeMode::Dark => &mut self.dark_palette,
            ThemeMode::Light => &mut self.light_palette,
        }
    }

    pub fn config_path() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("myRibbon").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
                cfg.icon_size = cfg.icon_size.clamp(28.0, 96.0);
                cfg.magnification = cfg.magnification.clamp(1.0, 1.5);
                cfg.corner_radius = cfg.corner_radius.clamp(6.0, 36.0);
                cfg.margin_from_edge = cfg.margin_from_edge.clamp(0.0, 48.0);
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn add_app(&mut self, name: String, path: String, custom_icon_path: Option<String>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.apps.push(AppEntry {
            id,
            name,
            path,
            custom_icon_path,
            is_separator: false,
        });
        id
    }

    pub fn add_separator(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.apps.push(AppEntry {
            id,
            name: "Διαχωριστικό".to_string(),
            path: String::new(),
            custom_icon_path: None,
            is_separator: true,
        });
        id
    }
}

/// On Windows, start by auto-discovering pinned applications from the Windows Taskbar.
#[cfg(windows)]
fn default_initial_apps() -> Vec<AppEntry> {
    let discovered = crate::win_shell::discover_taskbar_pinned_apps();
    discovered
        .into_iter()
        .enumerate()
        .map(|(i, item)| AppEntry {
            id: (i + 1) as u64,
            name: item.name,
            path: item.path,
            custom_icon_path: item.custom_icon_path,
            is_separator: false,
        })
        .collect()
}

/// Auto-discover common installed Linux desktop applications on first launch.
#[cfg(not(windows))]
fn default_initial_apps() -> Vec<AppEntry> {
    let candidates: [(&str, &[&str]); 7] = [
        (
            "Firefox",
            &[
                "/usr/share/applications/firefox.desktop",
                "/var/lib/snapd/desktop/applications/firefox_firefox.desktop",
                "/usr/share/applications/firefox-esr.desktop",
            ],
        ),
        (
            "Chromium / Chrome",
            &[
                "/usr/share/applications/google-chrome.desktop",
                "/usr/share/applications/chromium.desktop",
                "/usr/share/applications/chromium-browser.desktop",
            ],
        ),
        (
            "Files",
            &[
                "/usr/share/applications/org.gnome.Nautilus.desktop",
                "/usr/share/applications/org.kde.dolphin.desktop",
                "/usr/share/applications/thunar.desktop",
                "/usr/share/applications/nemo.desktop",
            ],
        ),
        (
            "Terminal",
            &[
                "/usr/share/applications/org.gnome.Terminal.desktop",
                "/usr/share/applications/org.kde.konsole.desktop",
                "/usr/share/applications/xfce4-terminal.desktop",
                "/usr/share/applications/kitty.desktop",
            ],
        ),
        (
            "VS Code",
            &[
                "/usr/share/applications/code.desktop",
                "/usr/share/applications/codium.desktop",
            ],
        ),
        (
            "Text Editor",
            &[
                "/usr/share/applications/org.gnome.TextEditor.desktop",
                "/usr/share/applications/org.gnome.gedit.desktop",
                "/usr/share/applications/org.kde.kate.desktop",
            ],
        ),
        (
            "Calculator",
            &[
                "/usr/share/applications/org.gnome.Calculator.desktop",
                "/usr/share/applications/org.kde.kcalc.desktop",
            ],
        ),
    ];

    let mut entries = Vec::new();
    let mut id = 1u64;

    for (name, paths) in candidates {
        if let Some(chosen) = paths.iter().copied().find(|p| Path::new(p).exists()) {
            entries.push(AppEntry {
                id,
                name: name.to_string(),
                path: chosen.to_string(),
                custom_icon_path: None,
                is_separator: false,
            });
            id += 1;
        }
    }

    entries
}

pub fn rgba_to_color32(c: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

pub fn color32_to_rgba(c: egui::Color32) -> [u8; 4] {
    c.to_srgba_unmultiplied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win_shell;

    #[test]
    fn bundled_assets_load_as_icons() {
        for asset in ["assets/myRibbon.png", "assets/myRibbon.ico"] {
            let extracted = win_shell::load_app_icon(asset, Some(asset));
            assert!(extracted.is_some(), "Failed to load icon asset {asset}");
            let icon = extracted.unwrap();
            assert!(icon.width > 0 && icon.height > 0);
            assert_eq!(icon.rgba.len(), icon.width * icon.height * 4);
            assert!(
                icon.rgba.chunks_exact(4).any(|p| p[3] > 0),
                "Icon asset {asset} is completely transparent"
            );
        }
    }

    #[test]
    fn config_roundtrip_serialization() {
        let mut cfg = AppConfig::default();
        cfg.add_separator();
        let json = serde_json::to_string(&cfg).expect("serialize config");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize config");
        assert_eq!(parsed.edge, cfg.edge);
        assert_eq!(parsed.theme_mode, cfg.theme_mode);
        assert!(parsed.apps.iter().any(|a| a.is_separator));
    }

    #[cfg(windows)]
    #[test]
    fn resolves_chained_lnk_shortcuts_recursively() {
        // Create temp target file -> lnk1 -> lnk2 and verify lnk2 resolves all the way to target
        let tmp = std::env::temp_dir().join("myribbon_lnk_chain_test");
        let _ = std::fs::create_dir_all(&tmp);
        let target_exe = tmp.join("dummy_target.exe");
        let _ = std::fs::write(&target_exe, b"MZ");
        let lnk1 = tmp.join("hop1.lnk");
        let lnk2 = tmp.join("hop2.lnk");

        let ps = format!(
            "$w = New-Object -ComObject WScript.Shell; \
             $s1 = $w.CreateShortcut('{}'); $s1.TargetPath = '{}'; $s1.Save(); \
             $s2 = $w.CreateShortcut('{}'); $s2.TargetPath = '{}'; $s2.Save();",
            lnk1.display(),
            target_exe.display(),
            lnk2.display(),
            lnk1.display()
        );
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .status()
            .expect("run powershell");
        assert!(status.success());

        let resolved = win_shell::resolve_shortcut_target(&lnk2.to_string_lossy());
        assert_eq!(resolved.name, "hop2");
        assert_eq!(
            resolved.path.to_lowercase(),
            target_exe.to_string_lossy().to_lowercase()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn monitor_work_area_is_valid() {
        let area = win_shell::get_primary_monitor_work_area();
        assert!(area.width() > 300 && area.height() > 200);
    }
}

