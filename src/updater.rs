use serde::Deserialize;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/pliroforikos/myRibbon/releases/latest";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub html_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    Downloading(UpdateInfo),
    Installing,
    ReadyToExit,
    Error(String),
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

fn parse_semver(s: &str) -> (u64, u64, u64) {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    parse_semver(remote) > parse_semver(current)
}

fn select_platform_asset(assets: &[GhAsset]) -> Option<(String, String)> {
    #[cfg(windows)]
    {
        if let Some(a) = assets
            .iter()
            .find(|a| a.name.to_lowercase().ends_with(".exe") && a.name.to_lowercase().contains("setup"))
            .or_else(|| assets.iter().find(|a| a.name.to_lowercase().ends_with(".exe")))
        {
            return Some((a.name.clone(), a.browser_download_url.clone()));
        }
        None
    }

    #[cfg(not(windows))]
    {
        // Prefer portable .tar.gz for seamless user-space self-update, else .deb
        if let Some(a) = assets
            .iter()
            .find(|a| a.name.to_lowercase().ends_with(".tar.gz"))
            .or_else(|| assets.iter().find(|a| a.name.to_lowercase().ends_with(".deb")))
        {
            return Some((a.name.clone(), a.browser_download_url.clone()));
        }
        None
    }
}

pub fn check_for_updates_async(
    state: Arc<Mutex<UpdateState>>,
    ctx: egui::Context,
    silent_on_error: bool,
) {
    if let Ok(mut guard) = state.lock() {
        if matches!(
            *guard,
            UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Installing
        ) {
            return;
        }
        *guard = UpdateState::Checking;
    }
    ctx.request_repaint();

    std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(12))
            .build();

        let ua = format!("myRibbon/{CURRENT_VERSION}");
        let result = agent
            .get(RELEASES_API_URL)
            .set("User-Agent", &ua)
            .set("Accept", "application/vnd.github+json")
            .call();

        let next_state = match result {
            Ok(resp) => match resp.into_json::<GhRelease>() {
                Ok(rel) => {
                    if is_newer_version(&rel.tag_name, CURRENT_VERSION) {
                        let (asset_name, download_url) = match select_platform_asset(&rel.assets) {
                            Some((n, u)) => (Some(n), Some(u)),
                            None => (None, None),
                        };
                        UpdateState::Available(UpdateInfo {
                            version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
                            html_url: rel.html_url,
                            download_url,
                            asset_name,
                        })
                    } else {
                        UpdateState::UpToDate
                    }
                }
                Err(e) => {
                    if silent_on_error {
                        UpdateState::Idle
                    } else {
                        UpdateState::Error(e.to_string())
                    }
                }
            },
            Err(e) => {
                if silent_on_error {
                    UpdateState::Idle
                } else {
                    UpdateState::Error(e.to_string())
                }
            }
        };

        if let Ok(mut guard) = state.lock() {
            *guard = next_state;
        }
        ctx.request_repaint();
    });
}

pub fn download_and_install_async(
    info: UpdateInfo,
    state: Arc<Mutex<UpdateState>>,
    ctx: egui::Context,
) {
    if let Ok(mut guard) = state.lock() {
        *guard = UpdateState::Downloading(info.clone());
    }
    ctx.request_repaint();

    std::thread::spawn(move || {
        let Some(url) = info.download_url.clone() else {
            let _ = crate::win_shell::launch_item(&info.html_url);
            if let Ok(mut guard) = state.lock() {
                *guard = UpdateState::Available(info);
            }
            ctx.request_repaint();
            return;
        };

        let file_name = info
            .asset_name
            .clone()
            .unwrap_or_else(|| format!("myRibbon-update-{}", info.version));
        let dest_path = std::env::temp_dir().join(&file_name);

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(12))
            .timeout_read(Duration::from_secs(120))
            .build();
        let ua = format!("myRibbon/{CURRENT_VERSION}");

        let download_res = (|| -> Result<(), String> {
            let resp = agent
                .get(&url)
                .set("User-Agent", &ua)
                .call()
                .map_err(|e| e.to_string())?;
            let mut reader = resp.into_reader();
            let mut file = std::fs::File::create(&dest_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut reader, &mut file).map_err(|e| e.to_string())?;
            file.flush().map_err(|e| e.to_string())?;
            Ok(())
        })();

        if let Err(err) = download_res {
            if let Ok(mut guard) = state.lock() {
                *guard = UpdateState::Error(err);
            }
            ctx.request_repaint();
            return;
        }

        if let Ok(mut guard) = state.lock() {
            *guard = UpdateState::Installing;
        }
        ctx.request_repaint();

        let launch_res = apply_downloaded_update(&dest_path, &info.html_url);
        if let Ok(mut guard) = state.lock() {
            *guard = match launch_res {
                Ok(should_exit) => {
                    if should_exit {
                        UpdateState::ReadyToExit
                    } else {
                        UpdateState::Available(info)
                    }
                }
                Err(e) => UpdateState::Error(e),
            };
        }
        ctx.request_repaint();
    });
}

#[cfg(windows)]
fn apply_downloaded_update(installer_path: &std::path::Path, _fallback_url: &str) -> Result<bool, String> {
    // Launch Inno Setup installer silently: closes current myRibbon, upgrades, and auto-relaunches!
    std::process::Command::new(installer_path)
        .args(["/SILENT", "/CLOSEAPPLICATIONS", "/SP-"])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(not(windows))]
fn apply_downloaded_update(pkg_path: &std::path::Path, fallback_url: &str) -> Result<bool, String> {
    let name = pkg_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_lowercase();

    if name.ends_with(".tar.gz") {
        let extract_dir = std::env::temp_dir().join("myribbon_update_extract");
        let _ = std::fs::remove_dir_all(&extract_dir);
        std::fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;

        let status = std::process::Command::new("tar")
            .args([
                "-xzf",
                &pkg_path.to_string_lossy(),
                "-C",
                &extract_dir.to_string_lossy(),
            ])
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Failed to extract Linux update archive".to_string());
        }

        // Find install.sh inside extracted directory and run it
        if let Ok(entries) = std::fs::read_dir(&extract_dir) {
            for entry in entries.flatten() {
                let install_sh = entry.path().join("install.sh");
                if install_sh.is_file() {
                    let st = std::process::Command::new("bash")
                        .arg(&install_sh)
                        .status()
                        .map_err(|e| e.to_string())?;
                    if st.success() {
                        if let Some(home) = dirs::home_dir() {
                            let new_bin = home.join(".local/bin/my_ribbon");
                            if new_bin.is_file() {
                                let _ = std::process::Command::new(new_bin).spawn();
                                return Ok(true);
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback (e.g. .deb requires sudo): open the release page or folder
    let _ = crate::win_shell::launch_item(fallback_url);
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(is_newer_version("v0.2.1", "v0.2.0"));
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.1.9", "0.2.0"));
    }
}
