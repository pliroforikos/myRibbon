use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

static DROPPED_PATHS_QUEUE: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
static DRAG_HOVERING: AtomicBool = AtomicBool::new(false);
static INTERACTIVE_REGIONS: OnceLock<Mutex<InteractiveRegions>> = OnceLock::new();
static WANT_PASSTHROUGH: AtomicBool = AtomicBool::new(false);
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static PASSTHROUGH_WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, Default)]
pub struct ScreenRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl ScreenRect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ScreenCircle {
    pub cx: f32,
    pub cy: f32,
    pub radius: f32,
}

impl ScreenCircle {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let dx = x - self.cx;
        let dy = y - self.cy;
        dx * dx + dy * dy <= self.radius * self.radius
    }
}

#[derive(Debug, Clone)]
pub struct InteractiveRegions {
    /// Physical screen rectangles that capture mouse/scroll/drop events.
    pub rects: Vec<ScreenRect>,
    /// Physical screen circles (open fan-out buttons & bridge).
    pub circles: Vec<ScreenCircle>,
    /// Keep window interactive regardless of cursor position (e.g. while dragging).
    pub force_interactive: bool,
}

impl Default for InteractiveRegions {
    fn default() -> Self {
        Self {
            rects: Vec::new(),
            circles: Vec::new(),
            force_interactive: true,
        }
    }
}

impl InteractiveRegions {
    pub fn should_capture(&self, x: f32, y: f32) -> bool {
        if self.force_interactive {
            return true;
        }
        self.rects.iter().any(|r| r.contains(x, y))
            || self.circles.iter().any(|c| c.contains(x, y))
    }
}

pub fn wants_mouse_passthrough() -> bool {
    WANT_PASSTHROUGH.load(Ordering::Acquire)
}

pub fn update_interactive_regions(regions: InteractiveRegions) {
    let lock = INTERACTIVE_REGIONS.get_or_init(|| Mutex::new(InteractiveRegions::default()));
    if let Ok(mut guard) = lock.lock() {
        *guard = regions;
    }
    #[cfg(windows)]
    {
        if let Some((cx, cy)) = get_cursor_pos() {
            let inside = DRAG_HOVERING.load(Ordering::Acquire)
                || lock
                    .lock()
                    .map(|g| g.should_capture(cx as f32, cy as f32))
                    .unwrap_or(true);
            WANT_PASSTHROUGH.store(!inside, Ordering::Release);
        }
    }
}

pub fn is_native_drag_hovering() -> bool {
    DRAG_HOVERING.load(Ordering::Acquire)
}

pub fn take_native_dropped_paths() -> Vec<PathBuf> {
    if let Some(q) = DROPPED_PATHS_QUEUE.get() {
        if let Ok(mut guard) = q.lock() {
            return std::mem::take(&mut *guard);
        }
    }
    Vec::new()
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorWorkArea {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl MonitorWorkArea {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

#[derive(Debug, Clone)]
pub struct ExtractedIcon {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub is_premultiplied: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedApp {
    pub name: String,
    pub path: String,
    pub custom_icon_path: Option<String>,
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows::Win32::Foundation::{
        BOOL, CloseHandle, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, SIZE, WAIT_OBJECT_0, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, ClientToScreen, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetMonitorInfoW, GetObjectW, HBITMAP,
        HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize, DVASPECT_CONTENT, FORMATETC, IDataObject, IPersistFile,
        STGM_READ, TYMED_HGLOBAL,
    };
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::{
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
        IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium,
        RevokeDragDrop,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, GetProcessId, WaitForInputIdle, WaitForSingleObject,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
    use windows::Win32::UI::Shell::{
        CIDA, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFOEX,
        DROPFILES, DragQueryFileW, HDROP, IContextMenu, IContextMenu2, IContextMenu3, ILCombine,
        ILFree, IShellFolder, IShellItem2, IShellItemImageFactory, IShellLinkW,
        SEE_MASK_NOCLOSEPROCESS, SEE_MASK_UNICODE, SHBindToParent, SHCreateItemFromParsingName,
        SHELLEXECUTEINFOW, SHGetPathFromIDListW, SHParseDisplayName, SIGDN_FILESYSPATH,
        SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
        ShellExecuteExW, ShellLink,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyMenu, DispatchMessageW, EnumWindows, GetCursorPos, GetForegroundWindow,
        GetMessageW, GetWindowThreadProcessId, HMENU, IsWindow, IsWindowVisible, MSG, MSGFLT_ALLOW,
        PostMessageW, RegisterClassW, SW_SHOWNORMAL,
        SetForegroundWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN,
        TrackPopupMenuEx, TranslateMessage, WM_COPYDATA, WM_DRAWITEM, WM_DROPFILES,
        WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WM_USER, WNDCLASSW,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows::core::{HSTRING, Interface, PCWSTR, implement};

    const WM_SHOW_CONTEXT_MENU: u32 = WM_USER + 101;
    const CMD_ID_FIRST: u32 = 1;
    const CMD_ID_LAST: u32 = 0x7FFF;

    // Thread-local active context menu interfaces so WndProc can forward menu messages
    // (for owner-drawn icons, "Send to", "Open with", etc.)
    thread_local! {
        static ACTIVE_CM2: std::cell::RefCell<Option<IContextMenu2>> = const { std::cell::RefCell::new(None) };
        static ACTIVE_CM3: std::cell::RefCell<Option<IContextMenu3>> = const { std::cell::RefCell::new(None) };
    }

    struct ContextMenuRequest {
        path: String,
        screen_x: i32,
        screen_y: i32,
    }

    static MENU_TX: OnceLock<Sender<ContextMenuRequest>> = OnceLock::new();
    static MENU_HWND: OnceLock<isize> = OnceLock::new();

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn expand_env_vars(raw: &str) -> String {
        if !raw.contains('%') {
            return raw.to_string();
        }
        let wide = to_wide_null(OsStr::new(raw));
        let mut buf = vec![0u16; 1024];
        let len = unsafe { ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), Some(&mut buf)) };
        if len > 1 && (len as usize) <= buf.len() {
            String::from_utf16_lossy(&buf[..(len as usize - 1)])
        } else {
            raw.to_string()
        }
    }

    /// Resolve a single `.lnk` shortcut using Win32 `IShellLinkW` + `IPersistFile`.
    fn read_lnk_target(lnk_path: &str) -> Option<String> {
        unsafe {
            let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = com_init.is_ok();

            let result = (|| -> Option<String> {
                let shell_link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let persist: IPersistFile = shell_link.cast().ok()?;
                let wide_lnk = to_wide_null(OsStr::new(lnk_path));
                persist.Load(PCWSTR(wide_lnk.as_ptr()), STGM_READ).ok()?;

                let mut path_buf = [0u16; 1024];
                if shell_link.GetPath(&mut path_buf, ptr::null_mut(), 0).is_err() {
                    return None;
                }
                let nul_pos = path_buf.iter().position(|&c| c == 0).unwrap_or(path_buf.len());
                let target = String::from_utf16_lossy(&path_buf[..nul_pos]).trim().to_string();
                if target.is_empty() {
                    return None;
                }
                let expanded = expand_env_vars(&target);
                Some(expanded)
            })();

            if should_uninit {
                CoUninitialize();
            }
            result
        }
    }

    const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
        fmtid: windows_core::GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
        pid: 2,
    };

    fn is_shell_uri(path: &str) -> bool {
        path.len() >= 6 && path[..6].eq_ignore_ascii_case("shell:")
    }

    fn looks_like_aumid(raw: &str) -> bool {
        !raw.is_empty()
            && !raw.contains('\\')
            && !raw.contains('/')
            && !raw.contains(':')
            && !Path::new(raw).exists()
    }

    /// Resolve a Windows Start Menu / Store `shell:AppsFolder\<AUMID>` item into its real
    /// display name and (when it's a Win32 desktop app like PowerShell 7) its target `.exe`.
    fn resolve_apps_folder_item(shell_uri: &str) -> Option<(String, String)> {
        unsafe {
            let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = com_init.is_ok();

            let result = (|| -> Option<(String, String)> {
                let huri = HSTRING::from(shell_uri);
                let item: IShellItem2 = SHCreateItemFromParsingName(&huri, None).ok()?;

                let display_name = item
                    .GetDisplayName(SIGDN_NORMALDISPLAY)
                    .ok()
                    .and_then(|pwstr| {
                        let s = pwstr.to_string().ok();
                        CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
                        s
                    })
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| shell_uri.to_string());

                // Try resolving to an actual executable path (works for Win32 Start Menu apps!)
                let target_from_prop = item
                    .GetString(&PKEY_LINK_TARGET_PARSING_PATH)
                    .ok()
                    .and_then(|pwstr| {
                        let s = pwstr.to_string().ok();
                        CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
                        s
                    })
                    .map(|s| expand_env_vars(s.trim()))
                    .filter(|s| !s.is_empty() && Path::new(s).exists());

                let target_from_fs = item
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .ok()
                    .and_then(|pwstr| {
                        let s = pwstr.to_string().ok();
                        CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
                        s
                    })
                    .filter(|s| !s.is_empty() && Path::new(s).exists());

                let best_path = target_from_prop
                    .or(target_from_fs)
                    .unwrap_or_else(|| shell_uri.to_string());

                Some((display_name, best_path))
            })();

            if should_uninit {
                CoUninitialize();
            }
            result
        }
    }

    /// Recursively resolve `.lnk` shortcut chains, filesystem symlinks, and Windows Start Menu
    /// `shell:AppsFolder` AUMIDs down to the final launchable target & real display name.
    pub fn resolve_shortcut_target(raw_path: &str) -> ResolvedApp {
        let initial = raw_path.trim().trim_matches('"').to_string();

        // Handle Windows Start Menu / UWP / Store AppUserModelID drops (e.g. PowerShell 7, Terminal, Calculator)
        if is_shell_uri(&initial) || looks_like_aumid(&initial) {
            let shell_uri = if is_shell_uri(&initial) {
                initial.clone()
            } else {
                format!("shell:AppsFolder\\{initial}")
            };
            if let Some((display_name, resolved_path)) = resolve_apps_folder_item(&shell_uri) {
                if !is_shell_uri(&resolved_path) {
                    let mut final_app = resolve_shortcut_target(&resolved_path);
                    final_app.name = display_name;
                    return final_app;
                }
                return ResolvedApp {
                    name: display_name,
                    path: resolved_path,
                    custom_icon_path: None,
                };
            }
            return ResolvedApp {
                name: initial.clone(),
                path: shell_uri,
                custom_icon_path: None,
            };
        }

        let display_name = Path::new(&initial)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Εφαρμογή".to_string());

        let mut current = initial.clone();
        let mut visited = std::collections::HashSet::new();

        for _ in 0..12 {
            let key = current.to_lowercase();
            if !visited.insert(key) {
                break;
            }

            // Follow filesystem symlinks first
            if let Ok(meta) = std::fs::symlink_metadata(&current) {
                if meta.file_type().is_symlink() {
                    if let Ok(canon) = std::fs::canonicalize(&current) {
                        let s = canon.to_string_lossy().to_string();
                        let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
                        if Path::new(&stripped).exists() {
                            current = stripped;
                            continue;
                        }
                    }
                }
            }

            let is_lnk = Path::new(&current)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);

            if !is_lnk {
                break;
            }

            match read_lnk_target(&current) {
                Some(next) => {
                    let next_path = Path::new(&next);
                    // Ignore broken targets or MSI advertised icon stubs (.ico/.dll)
                    let is_icon_stub = next_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("ico") || e.eq_ignore_ascii_case("dll"))
                        .unwrap_or(false);
                    if next_path.exists() && !is_icon_stub {
                        current = next;
                    } else {
                        break;
                    }
                }
                None => break,
            }
        }

        ResolvedApp {
            name: display_name,
            path: current,
            custom_icon_path: None,
        }
    }

    /// Discover all applications currently pinned to the Windows Taskbar.
    pub fn discover_taskbar_pinned_apps() -> Vec<ResolvedApp> {
        let mut out = Vec::new();
        let Some(roaming) = dirs::config_dir() else {
            return out;
        };
        let taskbar_dir = roaming
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar");

        if !taskbar_dir.is_dir() {
            return out;
        }

        let mut lnk_files = Vec::new();
        collect_lnk_files(&taskbar_dir, 2, &mut lnk_files);
        lnk_files.sort();

        let mut seen_targets = std::collections::HashSet::new();
        for lnk in lnk_files {
            let lnk_str = lnk.to_string_lossy().to_string();
            let resolved = resolve_shortcut_target(&lnk_str);
            if seen_targets.insert(resolved.path.to_lowercase()) {
                out.push(resolved);
            }
        }

        out
    }

    fn collect_lnk_files(dir: &Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("lnk"))
                    .unwrap_or(false)
                {
                    out.push(p);
                }
            } else if p.is_dir() && depth > 0 {
                collect_lnk_files(&p, depth - 1, out);
            }
        }
    }

    struct FindWindowCtx {
        target_pid: u32,
        found: bool,
    }

    unsafe extern "system" fn enum_find_pid_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut FindWindowCtx) };
        if unsafe { IsWindowVisible(hwnd).as_bool() } {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid == ctx.target_pid {
                ctx.found = true;
                return BOOL(0); // stop enumerating
            }
        }
        BOOL(1)
    }

    fn process_has_visible_window(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let mut ctx = FindWindowCtx {
            target_pid: pid,
            found: false,
        };
        unsafe {
            let _ = EnumWindows(
                Some(enum_find_pid_window),
                LPARAM(&mut ctx as *mut FindWindowCtx as isize),
            );
        }
        ctx.found
    }

    fn foreground_changed_to_other_app(initial_fg: isize, own_pid: u32) -> bool {
        let fg = unsafe { GetForegroundWindow() };
        let fg_val = fg.0 as isize;
        if fg_val == 0 || fg_val == initial_fg {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        pid != 0 && pid != own_pid
    }

    /// Launches a Windows application / shortcut and returns an `Arc<AtomicBool>`
    /// that flips to `true` once the launched app has actually opened its window.
    pub fn launch_item(path: &str) -> Result<Arc<AtomicBool>, String> {
        let clean_path = path.trim().trim_matches('"');
        if clean_path.is_empty() {
            return Err("Κενή διαδρομή εφαρμογής".to_string());
        }

        let wide_path = to_wide_null(OsStr::new(clean_path));
        let shell_mode = is_shell_uri(clean_path);
        let wide_explorer = if shell_mode {
            Some(to_wide_null(OsStr::new("explorer.exe")))
        } else {
            None
        };

        // For direct executables/scripts (not .lnk or shell: URIs),
        // set lpDirectory to the executable's own folder just like Windows Explorer does.
        let p = Path::new(clean_path);
        let is_lnk = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false);
        let wide_dir = if !is_lnk && !shell_mode {
            p.parent()
                .filter(|dir| dir.is_dir())
                .map(|dir| to_wide_null(dir.as_os_str()))
        } else {
            None
        };
        let lp_dir = wide_dir
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null());

        let (lp_file, lp_params) = if let Some(ref exp) = wide_explorer {
            (PCWSTR(exp.as_ptr()), PCWSTR(wide_path.as_ptr()))
        } else {
            (PCWSTR(wide_path.as_ptr()), PCWSTR::null())
        };

        let initial_fg = unsafe { GetForegroundWindow().0 as isize };
        let own_pid = unsafe { GetCurrentProcessId() };

        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: HWND(ptr::null_mut()),
            lpVerb: PCWSTR::null(),
            lpFile: lp_file,
            lpParameters: lp_params,
            lpDirectory: lp_dir,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok.is_err() {
            return Err(format!("Αποτυχία εκκίνησης: {clean_path}"));
        }

        let done = Arc::new(AtomicBool::new(false));
        let done_worker = Arc::clone(&done);
        let hproc_raw = sei.hProcess.0 as isize;

        std::thread::spawn(move || {
            let started = Instant::now();
            let min_bounce = Duration::from_millis(1150);
            let max_wait = Duration::from_secs(12);

            if hproc_raw != 0 {
                let hproc = windows::Win32::Foundation::HANDLE(hproc_raw as *mut std::ffi::c_void);
                let target_pid = unsafe { GetProcessId(hproc) };

                // Wait briefly for Win32 GUI message loop initialization
                let _ = unsafe { WaitForInputIdle(hproc, 4000) };

                // Poll until either the launched process shows a visible window,
                // another app takes foreground (handles launchers/Electron/MSI/single-instance),
                // or the timeout elapses.
                let mut exited_at: Option<Instant> = None;
                while started.elapsed() < max_wait {
                    if process_has_visible_window(target_pid)
                        || foreground_changed_to_other_app(initial_fg, own_pid)
                    {
                        break;
                    }

                    // If a launcher stub exited (e.g. MSI or wrapper), wait up to 2.5s more for its child window
                    let is_exited = unsafe { WaitForSingleObject(hproc, 0) } == WAIT_OBJECT_0;
                    if is_exited {
                        let first_exit = *exited_at.get_or_insert_with(Instant::now);
                        if first_exit.elapsed() > Duration::from_millis(2500) {
                            break;
                        }
                    }

                    std::thread::sleep(Duration::from_millis(75));
                }

                let _ = unsafe { CloseHandle(hproc) };
            } else {
                // No process handle (e.g. Explorer folder / existing single-instance handler)
                let fallback_max = Duration::from_secs(4);
                while started.elapsed() < fallback_max {
                    if foreground_changed_to_other_app(initial_fg, own_pid) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(75));
                }
            }

            // Guarantee at least a brief, clear visual bounce even for instant apps
            if let Some(rem) = min_bounce.checked_sub(started.elapsed()) {
                std::thread::sleep(rem);
            }
            done_worker.store(true, Ordering::Release);
        });

        Ok(done)
    }

    #[allow(dead_code)]
    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        let mut pt = POINT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_ok() {
                Some((pt.x, pt.y))
            } else {
                None
            }
        }
    }

    pub fn get_monitor_work_area_at(x: i32, y: i32) -> MonitorWorkArea {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                let r: RECT = info.rcWork;
                return MonitorWorkArea {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                };
            }
        }
        MonitorWorkArea {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    }

    pub fn get_primary_monitor_work_area() -> MonitorWorkArea {
        get_monitor_work_area_at(0, 0)
    }

    /// Extract a high-resolution RGBA icon from any Windows file, `.lnk`, `.exe`, `.ico`, folder,
    /// or `shell:AppsFolder\<AUMID>` item using `IShellItemImageFactory`.
    pub fn extract_shell_icon(path: &str, desired_size: i32) -> Option<ExtractedIcon> {
        if !is_shell_uri(path) && !Path::new(path).exists() {
            return None;
        }
        unsafe {
            let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = com_init.is_ok();

            let result = (|| -> Option<ExtractedIcon> {
                let hpath = HSTRING::from(path);
                let factory: IShellItemImageFactory =
                    SHCreateItemFromParsingName(&hpath, None).ok()?;

                let size = SIZE {
                    cx: desired_size,
                    cy: desired_size,
                };

                let hbmp: HBITMAP = factory
                    .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
                    .or_else(|_| factory.GetImage(size, SIIGBF_RESIZETOFIT))
                    .ok()?;

                let extracted = hbitmap_to_rgba(hbmp);
                let _ = DeleteObject(HGDIOBJ(hbmp.0));
                extracted
            })();

            if should_uninit {
                CoUninitialize();
            }
            result
        }
    }

    unsafe fn hbitmap_to_rgba(hbmp: HBITMAP) -> Option<ExtractedIcon> {
        let mut bmp = BITMAP::default();
        let obj_res = unsafe {
            GetObjectW(
                HGDIOBJ(hbmp.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut _ as *mut std::ffi::c_void),
            )
        };
        if obj_res == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            return None;
        }

        let width = bmp.bmWidth as usize;
        let height = bmp.bmHeight as usize;

        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.is_invalid() {
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut pixels = vec![0u8; width * height * 4];
        let lines = unsafe {
            GetDIBits(
                hdc,
                hbmp,
                0,
                height as u32,
                Some(pixels.as_mut_ptr() as *mut std::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        let _ = unsafe { DeleteDC(hdc) };

        if lines == 0 {
            return None;
        }

        // Convert BGRA -> RGBA and detect alpha format
        let mut any_alpha = false;
        let mut any_rgb = false;
        let mut straight_alpha_detected = false;

        for chunk in pixels.chunks_exact_mut(4) {
            let b = chunk[0];
            let g = chunk[1];
            let r = chunk[2];
            let a = chunk[3];
            chunk[0] = r;
            chunk[1] = g;
            chunk[2] = b;
            chunk[3] = a;

            if a > 0 {
                any_alpha = true;
            }
            if r > 0 || g > 0 || b > 0 {
                any_rgb = true;
            }
            if r > a || g > a || b > a {
                straight_alpha_detected = true;
            }
        }

        // Legacy 24-bit icons sometimes leave alpha = 0 across the entire bitmap
        if !any_alpha && any_rgb {
            for chunk in pixels.chunks_exact_mut(4) {
                chunk[3] = 255;
            }
            straight_alpha_detected = true;
        }

        Some(ExtractedIcon {
            width,
            height,
            rgba: pixels,
            is_premultiplied: !straight_alpha_detected,
        })
    }

    unsafe extern "system" fn menu_helper_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_MENUCHAR => {
                let handled = ACTIVE_CM3.with(|cell| {
                    if let Some(cm3) = cell.borrow().as_ref() {
                        let mut lres = LRESULT(0);
                        if unsafe { cm3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut lres)) }.is_ok() {
                            return Some(lres);
                        }
                    }
                    None
                });
                if let Some(res) = handled {
                    return res;
                }
            }
            WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM => {
                let handled = ACTIVE_CM3.with(|cell| {
                    if let Some(cm3) = cell.borrow().as_ref() {
                        let mut lres = LRESULT(0);
                        if unsafe { cm3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut lres)) }.is_ok() {
                            return Some(lres);
                        }
                    }
                    None
                });
                if let Some(res) = handled {
                    return res;
                }
                let handled2 = ACTIVE_CM2.with(|cell| {
                    if let Some(cm2) = cell.borrow().as_ref() {
                        if unsafe { cm2.HandleMenuMsg(msg, wparam, lparam) }.is_ok() {
                            return true;
                        }
                    }
                    false
                });
                if handled2 {
                    return LRESULT(0);
                }
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn ensure_context_menu_thread() {
        if MENU_TX.get().is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel::<ContextMenuRequest>();
        let (ready_tx, ready_rx) = mpsc::channel::<isize>();

        std::thread::Builder::new()
            .name("win-shell-context-menu".to_string())
            .spawn(move || unsafe {
                let _ = OleInitialize(None);

                let class_name = to_wide_null(OsStr::new("MyRibbonShellMenuHelperWnd"));
                let hinstance = GetModuleHandleW(None).unwrap_or_default();

                let wc = WNDCLASSW {
                    lpfnWndProc: Some(menu_helper_wndproc),
                    hInstance: hinstance.into(),
                    lpszClassName: PCWSTR(class_name.as_ptr()),
                    ..Default::default()
                };
                RegisterClassW(&wc);

                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    hinstance,
                    None,
                )
                .unwrap_or(HWND(ptr::null_mut()));

                let _ = ready_tx.send(hwnd.0 as isize);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_SHOW_CONTEXT_MENU {
                        while let Ok(req) = rx.try_recv() {
                            show_context_menu_on_sta_thread(hwnd, &req.path, req.screen_x, req.screen_y);
                        }
                    } else {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .ok();

        if let Ok(hwnd_val) = ready_rx.recv() {
            let _ = MENU_HWND.set(hwnd_val);
            let _ = MENU_TX.set(tx);
        }
    }

    unsafe fn show_context_menu_on_sta_thread(hwnd: HWND, path: &str, x: i32, y: i32) {
        if hwnd.0.is_null() || (!is_shell_uri(path) && !Path::new(path).exists()) {
            return;
        }

        let wide_path = to_wide_null(OsStr::new(path));
        let mut pidl_full: *mut ITEMIDLIST = ptr::null_mut();
        if unsafe { SHParseDisplayName(PCWSTR(wide_path.as_ptr()), None, &mut pidl_full, 0, None) }
            .is_err()
            || pidl_full.is_null()
        {
            return;
        }

        let mut pidl_child: *mut ITEMIDLIST = ptr::null_mut();
        let parent_folder: Result<IShellFolder, _> =
            unsafe { SHBindToParent(pidl_full, Some(&mut pidl_child)) };

        if let Ok(folder) = parent_folder {
            if !pidl_child.is_null() {
                let child_arr = [pidl_child as *const ITEMIDLIST];
                let cm_res: Result<IContextMenu, _> =
                    unsafe { folder.GetUIObjectOf(hwnd, &child_arr, None) };

                if let Ok(cm) = cm_res {
                    let cm2: Option<IContextMenu2> = cm.cast().ok();
                    let cm3: Option<IContextMenu3> = cm.cast().ok();

                    ACTIVE_CM2.with(|c| *c.borrow_mut() = cm2);
                    ACTIVE_CM3.with(|c| *c.borrow_mut() = cm3);

                    if let Ok(hmenu) = unsafe { CreatePopupMenu() } {
                        let shift_down = unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
                        let mut flags = CMF_NORMAL;
                        if shift_down {
                            flags |= CMF_EXTENDEDVERBS;
                        }

                        if unsafe { cm.QueryContextMenu(hmenu, 0, CMD_ID_FIRST, CMD_ID_LAST, flags) }
                            .is_ok()
                        {
                            let _ = unsafe { SetForegroundWindow(hwnd) };
                            let cmd = unsafe {
                                TrackPopupMenuEx(
                                    hmenu,
                                    (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON).0,
                                    x,
                                    y,
                                    hwnd,
                                    None,
                                )
                            };
                            let _ = unsafe { PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0)) };

                            if cmd.0 > 0 {
                                let id_offset = (cmd.0 as u32).saturating_sub(CMD_ID_FIRST) as usize;
                                let invoke_info = CMINVOKECOMMANDINFOEX {
                                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                                    fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                                    hwnd,
                                    lpVerb: windows::core::PCSTR(id_offset as *const u8),
                                    lpVerbW: PCWSTR(id_offset as *const u16),
                                    nShow: SW_SHOWNORMAL.0,
                                    ptInvoke: POINT { x, y },
                                    ..Default::default()
                                };
                                let _ = unsafe {
                                    cm.InvokeCommand(
                                        &invoke_info as *const CMINVOKECOMMANDINFOEX as *const _,
                                    )
                                };
                            }
                        }
                        let _ = unsafe { DestroyMenu(HMENU(hmenu.0)) };
                    }

                    ACTIVE_CM2.with(|c| *c.borrow_mut() = None);
                    ACTIVE_CM3.with(|c| *c.borrow_mut() = None);
                }
            }
        }

        unsafe { CoTaskMemFree(Some(pidl_full as *const std::ffi::c_void)) };
    }

    pub fn show_windows_context_menu(path: &str) {
        ensure_context_menu_thread();
        let (x, y) = get_cursor_pos().unwrap_or((100, 100));
        if let (Some(tx), Some(&hwnd_val)) = (MENU_TX.get(), MENU_HWND.get()) {
            let _ = tx.send(ContextMenuRequest {
                path: path.to_string(),
                screen_x: x,
                screen_y: y,
            });
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_val as *mut std::ffi::c_void),
                    WM_SHOW_CONTEXT_MENU,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    // ========================================================================
    // Native COM-compliant Windows IDropTarget (replaces winit's buggy handler)
    // Supports CF_HDROP + Shell IDList Array (Desktop/Explorer/Start shortcuts)
    // ========================================================================

    fn choose_drop_effect(allowed: DROPEFFECT, valid: bool) -> DROPEFFECT {
        if !valid {
            return DROPEFFECT_NONE;
        }
        if (allowed.0 & DROPEFFECT_COPY.0) != 0 {
            DROPEFFECT_COPY
        } else if (allowed.0 & DROPEFFECT_LINK.0) != 0 {
            DROPEFFECT_LINK
        } else if (allowed.0 & DROPEFFECT_MOVE.0) != 0 {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_COPY
        }
    }

    #[implement(IDropTarget)]
    struct NativeDropTarget {
        hwnd: isize,
        egui_ctx: egui::Context,
        cf_shell_idlist: u16,
        can_accept: AtomicBool,
    }

    impl NativeDropTarget {
        fn wake_ui(&self) {
            self.egui_ctx.request_repaint();
            self.egui_ctx.request_repaint_after(Duration::from_millis(60));
            if self.hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(
                        HWND(self.hwnd as *mut std::ffi::c_void),
                        WM_NULL,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }

        fn hdrop_format() -> FORMATETC {
            FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            }
        }

        fn shell_idlist_format(&self) -> FORMATETC {
            FORMATETC {
                cfFormat: self.cf_shell_idlist,
                ptd: ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            }
        }

        fn accepts_data(&self, data_obj: &IDataObject) -> bool {
            let f_hdrop = Self::hdrop_format();
            if unsafe { data_obj.QueryGetData(&f_hdrop) }.is_ok() {
                return true;
            }
            if self.cf_shell_idlist != 0 {
                let f_idlist = self.shell_idlist_format();
                if unsafe { data_obj.QueryGetData(&f_idlist) }.is_ok() {
                    return true;
                }
            }
            false
        }

        unsafe fn parse_dropfiles_hglobal(hglobal: windows::Win32::Foundation::HGLOBAL) -> Vec<PathBuf> {
            let mut out = Vec::new();
            let base = unsafe { GlobalLock(hglobal) } as *const u8;
            if base.is_null() {
                return out;
            }
            let df = unsafe { (base as *const DROPFILES).read_unaligned() };
            let offset = df.pFiles as usize;
            if df.fWide.as_bool() {
                let mut p = unsafe { base.add(offset) as *const u16 };
                loop {
                    let mut len = 0usize;
                    while unsafe { p.add(len).read_unaligned() } != 0 {
                        len += 1;
                        if len > 4096 {
                            break;
                        }
                    }
                    if len == 0 {
                        break;
                    }
                    let mut chars = Vec::with_capacity(len);
                    for i in 0..len {
                        chars.push(unsafe { p.add(i).read_unaligned() });
                    }
                    let s = String::from_utf16_lossy(&chars);
                    if !s.is_empty() {
                        out.push(PathBuf::from(s));
                    }
                    p = unsafe { p.add(len + 1) };
                }
            }
            let _ = unsafe { GlobalUnlock(hglobal) };
            out
        }

        fn extract_paths(&self, data_obj: &IDataObject) -> Vec<PathBuf> {
            let mut paths = Vec::new();

            // 1. Primary: CF_HDROP (Explorer files, Desktop icons, .lnk shortcuts, Start Menu AUMIDs)
            let f_hdrop = Self::hdrop_format();
            if let Ok(mut medium) = unsafe { data_obj.GetData(&f_hdrop) } {
                unsafe {
                    let hdrop = HDROP(medium.u.hGlobal.0);
                    let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                    for i in 0..count {
                        let len = DragQueryFileW(hdrop, i, None);
                        if len > 0 {
                            let mut buf = vec![0u16; (len as usize) + 1];
                            let copied = DragQueryFileW(hdrop, i, Some(&mut buf));
                            if copied > 0 {
                                let s = String::from_utf16_lossy(&buf[..copied as usize]);
                                if !s.is_empty() {
                                    paths.push(PathBuf::from(s));
                                }
                            }
                        }
                    }
                    if paths.is_empty() {
                        paths = Self::parse_dropfiles_hglobal(medium.u.hGlobal);
                    }
                    ReleaseStgMedium(&mut medium);
                }
            }

            if !paths.is_empty() || self.cf_shell_idlist == 0 {
                return paths;
            }

            // 2. Fallback: Shell IDList Array (virtual Desktop / Start Menu shell items)
            let f_idlist = self.shell_idlist_format();
            if let Ok(mut medium) = unsafe { data_obj.GetData(&f_idlist) } {
                unsafe {
                    let ptr_base = GlobalLock(medium.u.hGlobal) as *const u8;
                    if !ptr_base.is_null() {
                        let cida_ptr = ptr_base as *const CIDA;
                        let count = std::ptr::addr_of!((*cida_ptr).cidl).read_unaligned() as usize;
                        let offsets_ptr = std::ptr::addr_of!((*cida_ptr).aoffset) as *const u32;
                        let parent_offset = offsets_ptr.read_unaligned() as usize;
                        let parent_pidl = ptr_base.add(parent_offset) as *const ITEMIDLIST;

                        for i in 1..=count {
                            let child_offset = offsets_ptr.add(i).read_unaligned() as usize;
                            let child_pidl = ptr_base.add(child_offset) as *const ITEMIDLIST;
                            let full_pidl = ILCombine(Some(parent_pidl), Some(child_pidl));
                            if !full_pidl.is_null() {
                                let mut buf = [0u16; 260];
                                if SHGetPathFromIDListW(full_pidl, &mut buf).as_bool() {
                                    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                                    let s = String::from_utf16_lossy(&buf[..nul]);
                                    if !s.is_empty() {
                                        paths.push(PathBuf::from(s));
                                    }
                                }
                                ILFree(Some(full_pidl));
                            }
                        }
                        let _ = GlobalUnlock(medium.u.hGlobal);
                    }
                    ReleaseStgMedium(&mut medium);
                }
            }

            paths
        }
    }

    impl IDropTarget_Impl for NativeDropTarget_Impl {
        fn DragEnter(
            &self,
            pdataobj: Option<&IDataObject>,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            let valid = pdataobj.map(|d| self.accepts_data(d)).unwrap_or(false);
            self.can_accept.store(valid, Ordering::Release);
            DRAG_HOVERING.store(valid, Ordering::Release);
            let allowed = if !pdweffect.is_null() {
                unsafe { *pdweffect }
            } else {
                DROPEFFECT_COPY
            };
            let chosen = choose_drop_effect(allowed, valid);
            if !pdweffect.is_null() {
                unsafe {
                    *pdweffect = chosen;
                }
            }
            self.wake_ui();
            Ok(())
        }

        fn DragOver(
            &self,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            let valid = self.can_accept.load(Ordering::Acquire);
            if !pdweffect.is_null() {
                unsafe {
                    *pdweffect = choose_drop_effect(*pdweffect, valid);
                }
            }
            Ok(())
        }

        fn DragLeave(&self) -> windows::core::Result<()> {
            self.can_accept.store(false, Ordering::Release);
            DRAG_HOVERING.store(false, Ordering::Release);
            self.wake_ui();
            Ok(())
        }

        fn Drop(
            &self,
            pdataobj: Option<&IDataObject>,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            self.can_accept.store(false, Ordering::Release);
            DRAG_HOVERING.store(false, Ordering::Release);

            let allowed = if !pdweffect.is_null() {
                unsafe { *pdweffect }
            } else {
                DROPEFFECT_COPY
            };

            let mut dropped_any = false;
            if let Some(data_obj) = pdataobj {
                let paths = self.extract_paths(data_obj);
                if !paths.is_empty() {
                    dropped_any = true;
                    let queue = DROPPED_PATHS_QUEUE.get_or_init(|| Mutex::new(Vec::new()));
                    if let Ok(mut guard) = queue.lock() {
                        guard.extend(paths);
                    }
                }
            }

            let chosen = choose_drop_effect(allowed, dropped_any);
            if !pdweffect.is_null() {
                unsafe {
                    *pdweffect = chosen;
                }
            }
            self.wake_ui();
            Ok(())
        }
    }

    /// Returns the exact physical screen coordinates of the main window's client-area top-left (0, 0).
    pub fn get_client_origin() -> Option<(i32, i32)> {
        let raw = MAIN_HWND.load(Ordering::Acquire);
        if raw == 0 {
            return None;
        }
        let hwnd = HWND(raw as *mut std::ffi::c_void);
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            if ClientToScreen(hwnd, &mut pt).as_bool() {
                Some((pt.x, pt.y))
            } else {
                None
            }
        }
    }

    fn start_passthrough_watcher(hwnd_raw: isize, egui_ctx: egui::Context) {
        if PASSTHROUGH_WATCHER_STARTED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        std::thread::Builder::new()
            .name("win-clickthrough-watcher".to_string())
            .spawn(move || {
                let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
                loop {
                    std::thread::sleep(Duration::from_millis(12));
                    if !unsafe { IsWindow(hwnd).as_bool() } {
                        break;
                    }
                    let Some((cx, cy)) = get_cursor_pos() else {
                        continue;
                    };
                    let inside = if DRAG_HOVERING.load(Ordering::Acquire) {
                        true
                    } else if let Some(lock) = INTERACTIVE_REGIONS.get() {
                        lock.lock()
                            .map(|g| g.should_capture(cx as f32, cy as f32))
                            .unwrap_or(true)
                    } else {
                        true
                    };

                    let want_pass = !inside;
                    let prev = WANT_PASSTHROUGH.swap(want_pass, Ordering::AcqRel);
                    if prev != want_pass {
                        egui_ctx.request_repaint();
                        unsafe {
                            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            })
            .ok();
    }

    /// Install our COM-compliant `IDropTarget` on the main eframe Win32 HWND
    /// and start the transparent click-through hit-region watcher.
    pub fn install_native_drop_target(hwnd_raw: isize, egui_ctx: egui::Context) {
        if hwnd_raw == 0 {
            return;
        }
        MAIN_HWND.store(hwnd_raw, Ordering::Release);
        start_passthrough_watcher(hwnd_raw, egui_ctx.clone());

        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        unsafe {
            let _ = OleInitialize(None);

            // Allow drag-and-drop messages across UIPI if needed
            const WM_COPYGLOBALDATA: u32 = 0x0049;
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, None);
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYGLOBALDATA, MSGFLT_ALLOW, None);

            // Revoke any existing winit handler first so RegisterDragDrop always succeeds
            let _ = RevokeDragDrop(hwnd);

            let fmt_name = to_wide_null(OsStr::new("Shell IDList Array"));
            let cf_shell_idlist = RegisterClipboardFormatW(PCWSTR(fmt_name.as_ptr())) as u16;

            let target: IDropTarget = NativeDropTarget {
                hwnd: hwnd_raw,
                egui_ctx,
                cf_shell_idlist,
                can_accept: AtomicBool::new(false),
            }
            .into();

            let _ = RegisterDragDrop(hwnd, &target);
        }
    }

    #[cfg(test)]
    mod drop_tests {
        use super::*;
        use windows::Win32::System::Com::IDataObject;

        #[test]
        fn real_shell_idataobject_extracts_path() {
            unsafe {
                let _ = OleInitialize(None);
                // Pick any existing file on Desktop or Cargo.toml
                let test_file = if Path::new(r"C:\Users\leon\Desktop\myNewspaper.lnk").exists() {
                    r"C:\Users\leon\Desktop\myNewspaper.lnk"
                } else {
                    r"d:\GitHub\myRibbon\Cargo.toml"
                };

                let wide = to_wide_null(OsStr::new(test_file));
                let mut pidl_full: *mut ITEMIDLIST = ptr::null_mut();
                SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl_full, 0, None)
                    .expect("SHParseDisplayName");
                let mut pidl_child: *mut ITEMIDLIST = ptr::null_mut();
                let folder: IShellFolder =
                    SHBindToParent(pidl_full, Some(&mut pidl_child)).expect("SHBindToParent");
                let arr = [pidl_child as *const ITEMIDLIST];
                let data_obj: IDataObject = folder
                    .GetUIObjectOf(HWND(ptr::null_mut()), &arr, None)
                    .expect("GetUIObjectOf IDataObject");

                let fmt_name = to_wide_null(OsStr::new("Shell IDList Array"));
                let cf_shell_idlist = RegisterClipboardFormatW(PCWSTR(fmt_name.as_ptr())) as u16;
                let target = NativeDropTarget {
                    hwnd: 0,
                    egui_ctx: egui::Context::default(),
                    cf_shell_idlist,
                    can_accept: AtomicBool::new(false),
                };

                let accepted = target.accepts_data(&data_obj);
                println!("accepted = {accepted}");
                let paths = target.extract_paths(&data_obj);
                println!("extracted paths = {paths:?}");

                CoTaskMemFree(Some(pidl_full as *const std::ffi::c_void));
                assert!(accepted, "IDataObject should be accepted");
                assert!(!paths.is_empty(), "extract_paths returned empty!");
            }
        }

        #[test]
        fn resolves_start_menu_aumid_and_extracts_icon() {
            let aumid = "Microsoft.AutoGenerated.{A49227EA-5AF0-D494-A3F1-0918A278ED71}";
            let resolved = resolve_shortcut_target(aumid);
            if resolved.name != aumid {
                let icon = extract_shell_icon(&resolved.path, 128);
                assert!(icon.is_some(), "Should extract icon for {}", resolved.path);
            }
        }
    }
}

#[cfg(not(windows))]
mod win_impl {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    #[derive(Default)]
    struct DesktopEntryInfo {
        name: Option<String>,
        exec: Option<String>,
        icon: Option<String>,
        work_dir: Option<String>,
    }

    fn parse_desktop_file(path: &Path) -> Option<DesktopEntryInfo> {
        let content = fs::read_to_string(path).ok()?;
        let mut in_main_section = false;
        let mut info = DesktopEntryInfo::default();

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_main_section = line == "[Desktop Entry]";
                continue;
            }
            if !in_main_section {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim().to_string();
                match key {
                    "Name" if info.name.is_none() => info.name = Some(val),
                    "Exec" if info.exec.is_none() => info.exec = Some(val),
                    "Icon" if info.icon.is_none() => info.icon = Some(val),
                    "Path" if info.work_dir.is_none() => info.work_dir = Some(val),
                    _ => {}
                }
            }
        }
        Some(info)
    }

    fn find_in_path(bin: &str) -> Option<PathBuf> {
        let p = Path::new(bin);
        if p.is_absolute() && p.is_file() {
            return Some(p.to_path_buf());
        }
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    /// Recursively follow symlinks and resolve `.desktop` launchers on Linux to the final target binary when possible.
    pub fn resolve_shortcut_target(raw_path: &str) -> ResolvedApp {
        let initial = raw_path.trim().trim_matches('"').to_string();
        let mut display_name = Path::new(&initial)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Εφαρμογή".to_string());

        let mut current = initial;
        let mut custom_icon: Option<String> = None;
        let mut visited = std::collections::HashSet::new();

        for _ in 0..12 {
            if !visited.insert(current.clone()) {
                break;
            }
            if let Ok(meta) = fs::symlink_metadata(&current) {
                if meta.file_type().is_symlink() {
                    if let Ok(canon) = fs::canonicalize(&current) {
                        current = canon.to_string_lossy().to_string();
                        continue;
                    }
                }
            }
            let p = Path::new(&current);
            let is_desktop = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("desktop"))
                .unwrap_or(false);
            if !is_desktop {
                break;
            }
            if let Some(info) = parse_desktop_file(p) {
                if let Some(n) = info.name {
                    if !n.is_empty() {
                        display_name = n;
                    }
                }
                if let Some(icon_ref) = info.icon {
                    if let Some(icon_path) = resolve_freedesktop_icon(&icon_ref) {
                        custom_icon = Some(icon_path.to_string_lossy().to_string());
                    }
                }
                if let Some(exec_line) = info.exec {
                    let parts = split_exec_args(&exec_line);
                    // Only unwrap to direct binary if Exec has no extra required flags
                    if parts.len() == 1 {
                        if let Some(bin_path) = find_in_path(&parts[0]) {
                            let resolved_bin = fs::canonicalize(&bin_path).unwrap_or(bin_path);
                            current = resolved_bin.to_string_lossy().to_string();
                            continue;
                        }
                    }
                }
            }
            break;
        }

        ResolvedApp {
            name: display_name,
            path: current,
            custom_icon_path: custom_icon,
        }
    }

    #[allow(dead_code)]
    pub fn discover_taskbar_pinned_apps() -> Vec<ResolvedApp> {
        Vec::new()
    }

    fn split_exec_args(exec_line: &str) -> Vec<String> {
        let mut args = Vec::new();
        let mut cur = String::new();
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;

        for ch in exec_line.chars() {
            if escaped {
                cur.push(ch);
                escaped = false;
                continue;
            }
            match ch {
                '\\' if !in_single => escaped = true,
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                c if c.is_whitespace() && !in_single && !in_double => {
                    if !cur.is_empty() {
                        args.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            }
        }
        if !cur.is_empty() {
            args.push(cur);
        }

        // Remove Freedesktop Exec field codes (%u, %U, %f, %F, %i, %c, %k, etc.)
        args.into_iter()
            .filter(|a| !(a.starts_with('%') && a.len() == 2))
            .collect()
    }

    fn active_x11_window_id() -> Option<String> {
        let out = Command::new("xdotool")
            .arg("getactivewindow")
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        None
    }

    pub fn launch_item(path: &str) -> Result<Arc<AtomicBool>, String> {
        let clean = path.trim().trim_matches('"');
        if clean.is_empty() {
            return Err("Κενή διαδρομή εφαρμογής".to_string());
        }
        let p = Path::new(clean);
        let initial_win = active_x11_window_id();

        let spawned = if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("desktop"))
            .unwrap_or(false)
        {
            if let Some(info) = parse_desktop_file(p) {
                if let Some(exec_line) = info.exec {
                    let parts = split_exec_args(&exec_line);
                    if let Some((cmd, args)) = parts.split_first() {
                        let mut c = Command::new(cmd);
                        c.args(args)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null());
                        if let Some(wd) = info.work_dir {
                            if Path::new(&wd).is_dir() {
                                c.current_dir(wd);
                            }
                        }
                        c.spawn().ok()
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
            .or_else(|| {
                Command::new("gio")
                    .args(["launch", clean])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })
            .or_else(|| {
                Command::new("xdg-open")
                    .arg(clean)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })
        } else {
            // Try direct executable first; if that fails (e.g. document/folder/URL), use xdg-open
            let direct = if p.is_file() {
                let mut c = Command::new(clean);
                c.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
                    c.current_dir(parent);
                }
                c.spawn().ok()
            } else {
                None
            };
            direct.or_else(|| {
                Command::new("xdg-open")
                    .arg(clean)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })
        };

        if spawned.is_none() {
            return Err(format!("Αποτυχία εκκίνησης: {clean}"));
        }

        let done = Arc::new(AtomicBool::new(false));
        let done_worker = Arc::clone(&done);

        std::thread::spawn(move || {
            let started = Instant::now();
            let min_bounce = Duration::from_millis(1200);
            let max_wait = Duration::from_millis(4500);

            if let Some(init_id) = initial_win {
                while started.elapsed() < max_wait {
                    if let Some(now_id) = active_x11_window_id() {
                        if now_id != init_id {
                            break;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(90));
                }
            } else {
                std::thread::sleep(Duration::from_millis(1600));
            }

            if let Some(rem) = min_bounce.checked_sub(started.elapsed()) {
                std::thread::sleep(rem);
            }
            done_worker.store(true, Ordering::Release);
        });

        Ok(done)
    }

    pub fn open_containing_folder(path: &str) {
        let p = Path::new(path.trim().trim_matches('"'));
        let target = if p.is_dir() {
            p
        } else {
            p.parent().unwrap_or(p)
        };
        let _ = Command::new("xdg-open")
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    #[allow(dead_code)]
    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        let out = Command::new("xdotool")
            .args(["getmouselocation", "--shell"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut x: Option<i32> = None;
        let mut y: Option<i32> = None;
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("X=") {
                x = v.trim().parse().ok();
            } else if let Some(v) = line.strip_prefix("Y=") {
                y = v.trim().parse().ok();
            }
        }
        Some((x?, y?))
    }

    fn query_x11_work_area() -> Option<MonitorWorkArea> {
        let out = Command::new("xprop")
            .args(["-root", "_NET_WORKAREA"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let rhs = text.split_once('=')?.1;
        let nums: Vec<i32> = rhs
            .split(',')
            .filter_map(|part| part.trim().parse::<i32>().ok())
            .collect();
        if nums.len() >= 4 && nums[2] > 200 && nums[3] > 200 {
            return Some(MonitorWorkArea {
                left: nums[0],
                top: nums[1],
                right: nums[0] + nums[2],
                bottom: nums[1] + nums[3],
            });
        }
        None
    }

    #[allow(dead_code)]
    pub fn get_monitor_work_area_at(_x: i32, _y: i32) -> MonitorWorkArea {
        query_x11_work_area().unwrap_or(MonitorWorkArea {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        })
    }

    pub fn get_primary_monitor_work_area() -> MonitorWorkArea {
        get_monitor_work_area_at(0, 0)
    }

    fn rasterize_svg(path: &Path, desired_size: u32) -> Option<ExtractedIcon> {
        let data = fs::read(path).ok()?;
        let opt = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_data(&data, &opt).ok()?;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(desired_size, desired_size)?;

        let size = tree.size();
        let sx = desired_size as f32 / size.width().max(1.0);
        let sy = desired_size as f32 / size.height().max(1.0);
        let scale = sx.min(sy);
        let tx = (desired_size as f32 - size.width() * scale) * 0.5;
        let ty = (desired_size as f32 - size.height() * scale) * 0.5;
        let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);

        resvg::render(&tree, transform, &mut pixmap.as_mut());

        Some(ExtractedIcon {
            width: desired_size as usize,
            height: desired_size as usize,
            rgba: pixmap.take(),
            is_premultiplied: true,
        })
    }

    fn load_image_or_svg(path: &Path, desired_size: i32) -> Option<ExtractedIcon> {
        if !path.is_file() {
            return None;
        }
        let is_svg = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
            .unwrap_or(false);
        if is_svg {
            return rasterize_svg(path, desired_size.clamp(32, 256) as u32);
        }
        let img = image::open(path).ok()?;
        let rgba = img.into_rgba8();
        let (w, h) = rgba.dimensions();
        Some(ExtractedIcon {
            width: w as usize,
            height: h as usize,
            rgba: rgba.into_raw(),
            is_premultiplied: false,
        })
    }

    fn resolve_freedesktop_icon(icon_name: &str) -> Option<PathBuf> {
        let direct = Path::new(icon_name);
        if direct.is_absolute() && direct.is_file() {
            return Some(direct.to_path_buf());
        }

        let mut roots = Vec::new();
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join(".local/share/icons"));
            roots.push(home.join(".icons"));
        }
        roots.push(PathBuf::from("/usr/share/icons"));
        roots.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
        roots.push(PathBuf::from("/usr/local/share/icons"));

        let themes = ["Yaru", "Papirus", "breeze", "Adwaita", "hicolor"];
        let sizes = ["256x256", "128x128", "96x96", "64x64", "48x48", "scalable"];
        let cats = ["apps", "categories", "places", "mimetypes"];
        let exts = ["png", "svg", "xpm"];

        for root in &roots {
            if !root.is_dir() {
                continue;
            }
            for theme in themes {
                let theme_dir = root.join(theme);
                if !theme_dir.is_dir() {
                    continue;
                }
                for sz in sizes {
                    for cat in cats {
                        let base = theme_dir.join(sz).join(cat);
                        if !base.is_dir() {
                            continue;
                        }
                        for ext in exts {
                            let candidate = base.join(format!("{icon_name}.{ext}"));
                            if candidate.is_file() {
                                return Some(candidate);
                            }
                        }
                    }
                }
            }
        }

        // Check /usr/share/pixmaps
        let pixmaps = Path::new("/usr/share/pixmaps");
        if pixmaps.is_dir() {
            for ext in exts {
                let candidate = pixmaps.join(format!("{icon_name}.{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            let exact = pixmaps.join(icon_name);
            if exact.is_file() {
                return Some(exact);
            }
        }

        None
    }

    pub fn extract_shell_icon(path: &str, desired_size: i32) -> Option<ExtractedIcon> {
        let p = Path::new(path.trim().trim_matches('"'));
        if p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("desktop"))
            .unwrap_or(false)
        {
            let info = parse_desktop_file(p)?;
            let icon_ref = info.icon?;
            let icon_path = resolve_freedesktop_icon(&icon_ref)?;
            return load_image_or_svg(&icon_path, desired_size);
        }

        // Direct image / svg file
        if let Some(icon) = load_image_or_svg(p, desired_size) {
            return Some(icon);
        }

        // Try matching executable stem against Freedesktop icon themes
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            let lower = stem.to_lowercase();
            if let Some(icon_path) =
                resolve_freedesktop_icon(stem).or_else(|| resolve_freedesktop_icon(&lower))
            {
                return load_image_or_svg(&icon_path, desired_size);
            }
        }

        None
    }

    #[allow(dead_code)]
    pub fn get_client_origin() -> Option<(i32, i32)> {
        None
    }

    #[allow(dead_code)]
    pub fn show_windows_context_menu(_path: &str) {}

    #[allow(dead_code)]
    pub fn install_native_drop_target(_hwnd_raw: isize, _egui_ctx: egui::Context) {}
}

#[cfg(test)]
mod hit_region_tests {
    use super::*;

    #[test]
    fn interactive_regions_click_through_above_pill() {
        let regions = InteractiveRegions {
            rects: vec![ScreenRect {
                left: 500.0,
                top: 960.0,
                right: 1420.0,
                bottom: 1030.0,
            }],
            circles: vec![ScreenCircle {
                cx: 1470.0,
                cy: 935.0,
                radius: 21.0,
            }],
            force_interactive: false,
        };

        // Inside visible dock pill -> interactive
        assert!(regions.should_capture(900.0, 995.0));
        // Transparent headroom directly above icons -> click-through!
        assert!(!regions.should_capture(900.0, 920.0));
        // Transparent side margin -> click-through!
        assert!(!regions.should_capture(470.0, 995.0));
        // Open fan button -> interactive!
        assert!(regions.should_capture(1470.0, 935.0));
        // Empty space next to fan button -> click-through!
        assert!(!regions.should_capture(1470.0, 890.0));
    }
}

pub use win_impl::*;

/// Load a custom image file (`.png`, `.ico`, `.jpg`, `.bmp`, `.webp`) or extract the native Windows shell icon.
pub fn load_app_icon(app_path: &str, custom_icon_path: Option<&str>) -> Option<ExtractedIcon> {
    if let Some(custom) = custom_icon_path {
        let trimmed = custom.trim();
        if !trimmed.is_empty() && Path::new(trimmed).exists() {
            // Try loading as an image first (PNG, ICO, JPG, etc.)
            if let Ok(img) = image::open(trimmed) {
                let rgba = img.into_rgba8();
                let (w, h) = rgba.dimensions();
                return Some(ExtractedIcon {
                    width: w as usize,
                    height: h as usize,
                    rgba: rgba.into_raw(),
                    is_premultiplied: false,
                });
            }
            // Fallback: extract shell icon from the custom icon path (e.g. an .exe or .dll)
            if let Some(icon) = extract_shell_icon(trimmed, 128) {
                return Some(icon);
            }
        }
    }

    extract_shell_icon(app_path, 128)
}
