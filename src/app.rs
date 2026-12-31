use crate::config::{
    AppConfig, AppEntry, DockEdge, ThemeMode, ThemePalette, color32_to_rgba, rgba_to_color32,
};
use crate::i18n::{self, Language};
use crate::icons::{self, IconCache};
use crate::updater::{self, UpdateState};
use crate::win_shell::{self, InteractiveRegions, MonitorWorkArea, ScreenCircle, ScreenRect};
use egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId, WindowLevel,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

struct LaunchBounce {
    started: Instant,
    done: Arc<AtomicBool>,
    /// Once `done` flips true, finish the current hop smoothly back to rest
    finish_at_secs: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManagerTab {
    Icons,
    Appearance,
}

#[derive(Debug, Clone, Default)]
struct AppEditorDraft {
    editing_id: Option<u64>,
    name: String,
    path: String,
    custom_icon_path: String,
}

#[derive(Debug, Clone, Copy)]
struct DockGeometry {
    window_size: Vec2,
    pill_rect: Rect,
    grip_rect: Rect,
    apps_origin: Pos2,
    divider_a: Pos2,
    divider_b: Pos2,
    gear_rect: Rect,
    icon_gap: f32,
    sep_slot_width: f32,
    mag_extra: f32,
    fan_radius: f32,
    fan_btn_size: f32,
}

pub struct RibbonApp {
    config: AppConfig,
    icon_cache: IconCache,

    // Smooth per-app hover scale & macOS launch bounce animation
    icon_scales: HashMap<u64, f32>,
    launch_bounces: HashMap<u64, LaunchBounce>,

    // Collapsible gear fan-out ("βεντάλια") state
    fan_open: bool,
    fan_progress: f32,

    // Drag-to-edge state
    dragging: bool,
    #[cfg(windows)]
    drag_grab_offset: Vec2,
    #[cfg(windows)]
    drag_snap_target: Option<DockEdge>,
    #[cfg(not(windows))]
    linux_drag_armed: Option<Instant>,
    #[cfg(not(windows))]
    linux_drag_start_pos: Option<Pos2>,
    #[cfg(not(windows))]
    linux_drag_last_pos: Option<Pos2>,
    #[cfg(not(windows))]
    linux_drag_last_move: Option<Instant>,
    #[cfg(not(windows))]
    linux_drag_started_at: Option<Instant>,
    #[cfg(not(windows))]
    linux_reposition_until: Option<Instant>,
    active_monitor: MonitorWorkArea,

    // Window sync state
    last_applied_size: Option<Vec2>,
    last_applied_pos: Option<Pos2>,
    last_applied_top: Option<bool>,
    mouse_passthrough: bool,
    needs_reposition: bool,

    // Secondary manager window (Icon Editor & Appearance Settings)
    manager_open: bool,
    manager_tab: ManagerTab,
    editor_draft: Option<AppEditorDraft>,
    status_toast: Option<(String, Instant)>,

    // Auto-update state
    update_state: Arc<Mutex<UpdateState>>,
    startup_update_checked: bool,
}

impl RibbonApp {
    pub fn new(config: AppConfig) -> Self {
        let primary = win_shell::get_primary_monitor_work_area();
        Self {
            config,
            icon_cache: IconCache::default(),
            icon_scales: HashMap::new(),
            launch_bounces: HashMap::new(),
            fan_open: false,
            fan_progress: 0.0,
            dragging: false,
            #[cfg(windows)]
            drag_grab_offset: Vec2::ZERO,
            #[cfg(windows)]
            drag_snap_target: None,
            #[cfg(not(windows))]
            linux_drag_armed: None,
            #[cfg(not(windows))]
            linux_drag_start_pos: None,
            #[cfg(not(windows))]
            linux_drag_last_pos: None,
            #[cfg(not(windows))]
            linux_drag_last_move: None,
            #[cfg(not(windows))]
            linux_drag_started_at: None,
            #[cfg(not(windows))]
            linux_reposition_until: None,
            active_monitor: primary,
            last_applied_size: None,
            last_applied_pos: None,
            last_applied_top: None,
            mouse_passthrough: false,
            needs_reposition: true,
            manager_open: false,
            manager_tab: ManagerTab::Icons,
            editor_draft: None,
            status_toast: None,
            update_state: Arc::new(Mutex::new(UpdateState::Idle)),
            startup_update_checked: false,
        }
    }

    fn current_update_state(&self) -> UpdateState {
        self.update_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or(UpdateState::Idle)
    }

    pub fn initial_window_size(config: &AppConfig) -> Vec2 {
        compute_dock_geometry(config, false).window_size
    }

    pub fn initial_window_position(config: &AppConfig) -> Pos2 {
        let primary = win_shell::get_primary_monitor_work_area();
        let geom = compute_dock_geometry(config, false);
        compute_docked_outer_position(primary, config.edge, config.margin_from_edge, &geom, 1.0)
    }

    fn save_config(&mut self) {
        if let Err(e) = self.config.save() {
            let prefix = i18n::tr(self.config.language).save_error_prefix;
            self.set_toast(format!("{prefix}: {e}"));
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    fn sync_window_geometry(&mut self, ctx: &egui::Context, geom: &DockGeometry) {
        // Apply always-on-top state
        if self.last_applied_top != Some(self.config.always_on_top) {
            let level = if self.config.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
            self.last_applied_top = Some(self.config.always_on_top);
        }

        // Apply inner size whenever layout size changes
        let size_changed = self
            .last_applied_size
            .map(|prev| (prev - geom.window_size).length_sq() > 0.25)
            .unwrap_or(true);

        if size_changed {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(geom.window_size));
            self.last_applied_size = Some(geom.window_size);
            if !self.dragging {
                self.needs_reposition = true;
            }
        }

        // Snap/reposition docked window to active edge & monitor work area
        if self.needs_reposition && !self.dragging {
            let ppp = ctx.pixels_per_point().max(0.5);
            #[cfg(not(windows))]
            if let Some(mon_size) = ctx.input(|i| i.viewport().monitor_size) {
                if self.active_monitor.right == 1920 && self.active_monitor.bottom == 1040 {
                    self.active_monitor = MonitorWorkArea {
                        left: 0,
                        top: (32.0 * ppp).round() as i32,
                        right: (mon_size.x * ppp).round() as i32,
                        bottom: (mon_size.y * ppp).round() as i32,
                    };
                }
            }
            let target_pos = compute_docked_outer_position(
                self.active_monitor,
                self.config.edge,
                self.config.margin_from_edge,
                geom,
                ppp,
            );
            let pos_changed = self
                .last_applied_pos
                .map(|prev| (prev - target_pos).length_sq() > 0.5)
                .unwrap_or(true);
            if pos_changed {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target_pos));
                self.last_applied_pos = Some(target_pos);
            }
            #[cfg(not(windows))]
            {
                // GNOME Mutter / XWayland sometimes ignores pre-map OuterPosition;
                // retry briefly after mapping until the window lands at `target_pos`.
                self.linux_reposition_until =
                    Some(Instant::now() + std::time::Duration::from_millis(500));
            }
            self.needs_reposition = false;
        }

        #[cfg(not(windows))]
        if let Some(deadline) = self.linux_reposition_until {
            let dragging_linux =
                self.linux_drag_armed.is_some() || self.linux_drag_started_at.is_some();
            if dragging_linux || Instant::now() > deadline {
                self.linux_reposition_until = None;
            } else if let Some(target_pos) = self.last_applied_pos {
                if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                    if (outer.min - target_pos).length() > 4.0 {
                        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target_pos));
                        ctx.request_repaint_after(std::time::Duration::from_millis(45));
                    } else {
                        self.linux_reposition_until = None;
                    }
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(45));
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let mut raw_paths: Vec<String> = Vec::new();

        // 1. Native Win32 IDropTarget queue (Windows)
        for p in win_shell::take_native_dropped_paths() {
            raw_paths.push(p.to_string_lossy().to_string());
        }

        // 2. Standard egui/winit dropped_files (Linux / fallback)
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                raw_paths.push(path.to_string_lossy().to_string());
            }
        }

        if raw_paths.is_empty() {
            return;
        }

        let mut added = 0usize;
        for raw in raw_paths {
            let resolved = win_shell::resolve_shortcut_target(&raw);
            self.config
                .add_app(resolved.name, resolved.path, resolved.custom_icon_path);
            added += 1;
        }
        if added > 0 {
            self.save_config();
            self.needs_reposition = true;
            let s = i18n::tr(self.config.language);
            self.set_toast(if added == 1 {
                s.added_single_toast.to_string()
            } else {
                i18n::added_multi_toast(self.config.language, added)
            });
        }
    }

    fn handle_ctrl_scroll_resize(&mut self, ctx: &egui::Context) {
        let (ctrl, scroll_y) = ctx.input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
        if ctrl && scroll_y.abs() > 1.0 {
            let delta = if scroll_y > 0.0 { 4.0 } else { -4.0 };
            let next = (self.config.icon_size + delta).clamp(28.0, 96.0);
            if (next - self.config.icon_size).abs() > 0.1 {
                self.config.icon_size = next;
                self.save_config();
                self.needs_reposition = true;
            }
        }
    }

    #[cfg(windows)]
    fn update_drag_to_edge(&mut self, ctx: &egui::Context, geom: &DockGeometry) {
        if !self.dragging {
            return;
        }

        let ppp = ctx.pixels_per_point().max(0.5);
        if let Some((cx, cy)) = win_shell::get_cursor_pos() {
            let mon = win_shell::get_monitor_work_area_at(cx, cy);
            self.active_monitor = mon;

            let target_logical = Pos2::new(
                cx as f32 / ppp - self.drag_grab_offset.x,
                cy as f32 / ppp - self.drag_grab_offset.y,
            );
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target_logical));
            self.last_applied_pos = Some(target_logical);

            // Detect nearest screen edge (normalized by monitor aspect ratio)
            let w = mon.width().max(1) as f32;
            let h = mon.height().max(1) as f32;
            let dl = ((cx - mon.left) as f32 / w).max(0.0);
            let dr = ((mon.right - cx) as f32 / w).max(0.0);
            let dt = ((cy - mon.top) as f32 / h).max(0.0);
            let db = ((mon.bottom - cy) as f32 / h).max(0.0);

            let nearest = [
                (DockEdge::Top, dt),
                (DockEdge::Bottom, db),
                (DockEdge::Left, dl),
                (DockEdge::Right, dr),
            ]
            .into_iter()
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(e, _)| e)
            .unwrap_or(self.config.edge);

            self.drag_snap_target = Some(nearest);
        }

        let primary_down = ctx.input(|i| i.pointer.primary_down());
        if !primary_down {
            self.dragging = false;
            if let Some(edge) = self.drag_snap_target.take() {
                if self.config.edge != edge {
                    self.config.edge = edge;
                    self.save_config();
                }
            }
            self.needs_reposition = true;
            // Recompute geometry immediately for the newly snapped edge
            let fan_active = self.fan_open || self.fan_progress > 0.005;
            let next_geom = compute_dock_geometry(&self.config, fan_active);
            self.sync_window_geometry(ctx, &next_geom);
        } else {
            ctx.request_repaint();
            let _ = geom;
        }
    }

    #[cfg(not(windows))]
    fn update_drag_to_edge(&mut self, ctx: &egui::Context, geom: &DockGeometry) {
        // 1. Complete deferred StartDrag once the window gains focus
        // (egui-winit silently drops ViewportCommand::StartDrag if !window.has_focus())
        if let Some(armed_at) = self.linux_drag_armed {
            let (focused, primary_down) = ctx.input(|i| {
                (
                    i.viewport().focused.unwrap_or(false),
                    i.pointer.primary_down(),
                )
            });
            if !primary_down && armed_at.elapsed() > std::time::Duration::from_millis(80) {
                self.linux_drag_armed = None;
            } else if focused {
                self.linux_drag_armed = None;
                self.linux_reposition_until = None;
                self.linux_drag_start_pos = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
                self.linux_drag_last_pos = self.linux_drag_start_pos;
                self.linux_drag_last_move = None;
                self.linux_drag_started_at = Some(Instant::now());
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            } else if armed_at.elapsed() > std::time::Duration::from_millis(350) {
                self.linux_drag_armed = None;
            } else {
                ctx.request_repaint();
            }
        }

        // 2. Monitor X11/XWayland window movement after StartDrag to snap cleanly to the nearest screen edge
        if let Some(started_at) = self.linux_drag_started_at {
            if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                let cur_min = outer.min;
                if self
                    .linux_drag_last_pos
                    .map(|p| (p - cur_min).length() > 1.5)
                    .unwrap_or(true)
                {
                    self.linux_drag_last_pos = Some(cur_min);
                    self.linux_drag_last_move = Some(Instant::now());
                }

                let moved_far = self
                    .linux_drag_start_pos
                    .map(|s| (s - cur_min).length() > 24.0)
                    .unwrap_or(false);
                let settled = self
                    .linux_drag_last_move
                    .map(|t| t.elapsed() > std::time::Duration::from_millis(240))
                    .unwrap_or(false);
                let primary_down = ctx.input(|i| i.pointer.primary_down());

                if moved_far && settled && !primary_down {
                    self.linux_drag_started_at = None;
                    let ppp = ctx.pixels_per_point().max(0.5);
                    let mon = self.active_monitor;
                    let cx = (outer.center().x * ppp).round() as i32;
                    let cy = (outer.center().y * ppp).round() as i32;
                    let w = mon.width().max(1) as f32;
                    let h = mon.height().max(1) as f32;
                    let dl = ((cx - mon.left) as f32 / w).max(0.0);
                    let dr = ((mon.right - cx) as f32 / w).max(0.0);
                    let dt = ((cy - mon.top) as f32 / h).max(0.0);
                    let db = ((mon.bottom - cy) as f32 / h).max(0.0);

                    let nearest = [
                        (DockEdge::Top, dt),
                        (DockEdge::Bottom, db),
                        (DockEdge::Left, dl),
                        (DockEdge::Right, dr),
                    ]
                    .into_iter()
                    .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(e, _)| e)
                    .unwrap_or(self.config.edge);

                    if self.config.edge != nearest {
                        self.config.edge = nearest;
                        self.save_config();
                    }
                    self.last_applied_pos = None;
                    self.needs_reposition = true;
                    let fan_active = self.fan_open || self.fan_progress > 0.005;
                    let next_geom = compute_dock_geometry(&self.config, fan_active);
                    self.sync_window_geometry(ctx, &next_geom);
                } else if started_at.elapsed() > std::time::Duration::from_secs(6) {
                    self.linux_drag_started_at = None;
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
            } else if started_at.elapsed() > std::time::Duration::from_secs(1) {
                // Pure Wayland (outer_rect unavailable): let compositor keep free drag position
                self.linux_drag_started_at = None;
            }
        }
        let _ = geom;
    }

    fn render_dock(&mut self, ctx: &egui::Context) {
        // Trigger non-blocking startup update check once
        if !self.startup_update_checked {
            self.startup_update_checked = true;
            if self.config.auto_check_updates {
                updater::check_for_updates_async(self.update_state.clone(), ctx.clone(), true);
            }
        }

        let upd_state = self.current_update_state();
        if matches!(upd_state, UpdateState::ReadyToExit) {
            self.save_config();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let has_update_available = matches!(upd_state, UpdateState::Available(_));
        let s = i18n::tr(self.config.language);

        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
        let target_fan = if self.fan_open && !self.dragging {
            1.0_f32
        } else {
            0.0_f32
        };
        let mut animating = self.dragging;
        if (self.fan_progress - target_fan).abs() > 0.004 {
            let speed = 1.0 - (-16.0 * dt).exp();
            self.fan_progress += (target_fan - self.fan_progress) * speed;
            animating = true;
        } else {
            self.fan_progress = target_fan;
        }

        if self.fan_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.fan_open = false;
            animating = true;
        }

        let fan_active = self.fan_open || self.fan_progress > 0.005;
        let geom = compute_dock_geometry(&self.config, fan_active);
        self.sync_window_geometry(ctx, &geom);
        self.handle_dropped_files(ctx);
        self.handle_ctrl_scroll_resize(ctx);

        let drag_hovering = win_shell::is_native_drag_hovering()
            || ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Apply transparent click-through when cursor is outside visible dock pill & open fan buttons
        let want_passthrough =
            !self.dragging && !drag_hovering && win_shell::wants_mouse_passthrough();
        if self.mouse_passthrough != want_passthrough {
            self.mouse_passthrough = want_passthrough;
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(want_passthrough));
            if want_passthrough {
                // Smoothly finish shrinking magnified icons back to rest
                animating = true;
            }
        }

        let palette = self.config.active_palette().clone();
        let dock_bg = rgba_to_color32(palette.dock_bg);
        let accent = rgba_to_color32(palette.accent);
        let control_icon_col = rgba_to_color32(palette.control_icon);
        let control_hover_col = rgba_to_color32(palette.control_hover);
        let tooltip_bg = rgba_to_color32(palette.tooltip_bg);
        let tooltip_text = rgba_to_color32(palette.tooltip_text);

        let mut hovered_tooltip: Option<(String, Pos2)> = None;
        let mut interactive_rects: Vec<Rect> = vec![geom.pill_rect.expand(3.0)];
        let mut interactive_circles: Vec<(Pos2, f32)> = Vec::new();

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let full_rect = ui.max_rect();
                let painter = ui.painter();

                let pill_rect = geom.pill_rect;
                let max_r = (pill_rect.width().min(pill_rect.height()) * 0.5) as u8;
                let cr = (self.config.corner_radius as u8).min(max_r);

                // Clean borderless semi-transparent macOS-style rounded pill background
                painter.rect_filled(pill_rect, CornerRadius::same(cr), dock_bg);

                // Visual drop-zone highlight whenever a file/shortcut is dragged over the Ribbon!
                if drag_hovering {
                    let drop_tint = Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        42,
                    );
                    painter.rect_filled(pill_rect, CornerRadius::same(cr), drop_tint);
                    painter.rect_stroke(
                        pill_rect,
                        CornerRadius::same(cr),
                        Stroke::new(2.0_f32, accent),
                        StrokeKind::Inside,
                    );
                    hovered_tooltip = Some((s.drop_here_hint.to_string(), pill_rect.center()));
                }

                // Generous drag grip covering the entire grip end of the pill (plus divider strip)
                // so grabbing to move the dock is effortless without stealing clicks from app icons.
                let grip_hit_rect = if self.config.edge.is_horizontal() {
                    Rect::from_min_max(
                        pill_rect.min,
                        Pos2::new(
                            (geom.apps_origin.x - 2.0).max(geom.grip_rect.right() + 4.0),
                            pill_rect.bottom(),
                        ),
                    )
                } else {
                    Rect::from_min_max(
                        pill_rect.min,
                        Pos2::new(
                            pill_rect.right(),
                            (geom.apps_origin.y - 2.0).max(geom.grip_rect.bottom() + 4.0),
                        ),
                    )
                };
                let grip_resp = ui.interact(
                    grip_hit_rect,
                    egui::Id::new("dock_drag_grip"),
                    Sense::click_and_drag(),
                );

                let divider_hit_rect =
                    Rect::from_two_pos(geom.divider_a, geom.divider_b).expand(7.0);
                let div_drag_resp = ui.interact(
                    divider_hit_rect,
                    egui::Id::new("dock_divider_drag"),
                    Sense::drag(),
                );

                let any_grip_hovered = grip_resp.hovered() || div_drag_resp.hovered();
                if any_grip_hovered || self.dragging {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }

                #[cfg(windows)]
                if grip_resp.drag_started_by(egui::PointerButton::Primary)
                    || div_drag_resp.drag_started_by(egui::PointerButton::Primary)
                {
                    if win_shell::get_cursor_pos().is_some() {
                        self.dragging = true;
                        if let Some(ptr) = ctx.pointer_interact_pos() {
                            self.drag_grab_offset = ptr.to_vec2();
                        } else {
                            self.drag_grab_offset = pill_rect.center().to_vec2();
                        }
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                }

                #[cfg(not(windows))]
                {
                    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
                    let start_native_drag = (primary_pressed
                        && (grip_resp.is_pointer_button_down_on()
                            || div_drag_resp.is_pointer_button_down_on()))
                        || grip_resp.drag_started_by(egui::PointerButton::Primary)
                        || div_drag_resp.drag_started_by(egui::PointerButton::Primary);

                    if start_native_drag {
                        self.fan_open = false;
                        self.linux_reposition_until = None;
                        if ctx.input(|i| i.viewport().focused.unwrap_or(false)) {
                            self.linux_drag_armed = None;
                            self.linux_drag_start_pos =
                                ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
                            self.linux_drag_last_pos = self.linux_drag_start_pos;
                            self.linux_drag_last_move = None;
                            self.linux_drag_started_at = Some(Instant::now());
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        } else {
                            // Focus first so egui-winit does not silently drop StartDrag
                            ctx.send_viewport_cmd(ViewportCommand::Focus);
                            self.linux_drag_armed = Some(Instant::now());
                            ctx.request_repaint();
                        }
                    }
                }

                if !self.mouse_passthrough && any_grip_hovered && !self.dragging {
                    hovered_tooltip = Some((s.drag_to_edge_tip.to_string(), geom.grip_rect.center()));
                }

                let grip_col = Color32::from_rgba_unmultiplied(
                    control_icon_col.r(),
                    control_icon_col.g(),
                    control_icon_col.b(),
                    if grip_resp.hovered() { 210 } else { 115 },
                );
                icons::paint_drag_grip(
                    painter,
                    geom.grip_rect,
                    self.config.edge.is_horizontal(),
                    grip_col,
                );

                // Subtle macOS divider line between apps and control buttons
                let divider_col = Color32::from_rgba_unmultiplied(
                    control_icon_col.r(),
                    control_icon_col.g(),
                    control_icon_col.b(),
                    58,
                );
                painter.line_segment([geom.divider_a, geom.divider_b], Stroke::new(1.2_f32, divider_col));

                // ============================================================
                // Render Application Icons & Group Separators with macOS Magnification
                // ============================================================
                let horizontal = self.config.edge.is_horizontal();
                let icon_size = self.config.icon_size;
                let max_mag = self.config.magnification;
                let pointer_pos = if self.mouse_passthrough {
                    None
                } else {
                    ctx.input(|i| i.pointer.hover_pos())
                };

                let app_ids: Vec<u64> = self
                    .config
                    .apps
                    .iter()
                    .filter(|a| !a.is_separator)
                    .map(|a| a.id)
                    .collect();
                self.icon_cache.retain_ids(&app_ids);

                let mut app_to_launch: Option<(u64, String, String)> = None;
                #[cfg(windows)]
                let mut app_for_context_menu: Option<String> = None;

                if self.config.apps.is_empty() {
                    let empty_rect = Rect::from_min_size(
                        geom.apps_origin,
                        Vec2::splat(icon_size),
                    );
                    let resp = ui.interact(
                        empty_rect,
                        egui::Id::new("empty_add_hint"),
                        Sense::click(),
                    );
                    let plus_col = if resp.hovered() { accent } else { control_icon_col };
                    painter.rect_stroke(
                        empty_rect.shrink(4.0),
                        CornerRadius::same(12),
                        Stroke::new(1.5_f32, plus_col),
                        StrokeKind::Inside,
                    );
                    let c = empty_rect.center();
                    let arm = icon_size * 0.2;
                    painter.line_segment(
                        [Pos2::new(c.x - arm, c.y), Pos2::new(c.x + arm, c.y)],
                        Stroke::new(2.0_f32, plus_col),
                    );
                    painter.line_segment(
                        [Pos2::new(c.x, c.y - arm), Pos2::new(c.x, c.y + arm)],
                        Stroke::new(2.0_f32, plus_col),
                    );
                    if resp.clicked() {
                        self.manager_open = true;
                        self.manager_tab = ManagerTab::Icons;
                    }
                    if resp.hovered() {
                        hovered_tooltip = Some((s.add_app_tooltip.to_string(), empty_rect.center()));
                    }
                } else {
                    let apps_snapshot: Vec<AppEntry> = self.config.apps.clone();
                    let influence_radius = (icon_size + geom.icon_gap) * 1.85;
                    let mut cursor = 0.0_f32;

                    for (idx, app) in apps_snapshot.iter().enumerate() {
                        if idx > 0 {
                            cursor += geom.icon_gap;
                        }

                        if app.is_separator {
                            // Subtle macOS-style vertical (or horizontal) group divider line
                            let sep_col = Color32::from_rgba_unmultiplied(
                                control_icon_col.r(),
                                control_icon_col.g(),
                                control_icon_col.b(),
                                72,
                            );
                            let mid = cursor + geom.sep_slot_width * 0.5;
                            let inset = icon_size * 0.16;
                            if horizontal {
                                let x = geom.apps_origin.x + mid;
                                painter.line_segment(
                                    [
                                        Pos2::new(x, geom.apps_origin.y + inset),
                                        Pos2::new(x, geom.apps_origin.y + icon_size - inset),
                                    ],
                                    Stroke::new(1.25_f32, sep_col),
                                );
                            } else {
                                let y = geom.apps_origin.y + mid;
                                painter.line_segment(
                                    [
                                        Pos2::new(geom.apps_origin.x + inset, y),
                                        Pos2::new(geom.apps_origin.x + icon_size - inset, y),
                                    ],
                                    Stroke::new(1.25_f32, sep_col),
                                );
                            }
                            cursor += geom.sep_slot_width;
                            continue;
                        }

                        let base_min = if horizontal {
                            Pos2::new(geom.apps_origin.x + cursor, geom.apps_origin.y)
                        } else {
                            Pos2::new(geom.apps_origin.x, geom.apps_origin.y + cursor)
                        };
                        cursor += icon_size;

                        let base_rect = Rect::from_min_size(base_min, Vec2::splat(icon_size));
                        let base_center = base_rect.center();

                        // Smooth cosine bell macOS magnification curve
                        let mut target_scale = 1.0f32;
                        if !self.dragging {
                            if let Some(p) = pointer_pos {
                                let in_band = if horizontal {
                                    p.y >= pill_rect.top() - geom.mag_extra - 8.0
                                        && p.y <= pill_rect.bottom() + geom.mag_extra + 8.0
                                } else {
                                    p.x >= pill_rect.left() - geom.mag_extra - 8.0
                                        && p.x <= pill_rect.right() + geom.mag_extra + 8.0
                                };
                                if in_band {
                                    let axis_dist = if horizontal {
                                        (p.x - base_center.x).abs()
                                    } else {
                                        (p.y - base_center.y).abs()
                                    };
                                    if axis_dist < influence_radius {
                                        let norm = axis_dist / influence_radius;
                                        let bell = ((1.0 + (norm * std::f32::consts::PI).cos()) * 0.5)
                                            .clamp(0.0, 1.0);
                                        target_scale = 1.0 + (max_mag - 1.0) * bell;
                                    }
                                }
                            }
                        }

                        let cur_scale = self.icon_scales.entry(app.id).or_insert(1.0);
                        let lerp_speed = 1.0 - (-18.0 * dt).exp();
                        *cur_scale += (target_scale - *cur_scale) * lerp_speed;
                        if (*cur_scale - target_scale).abs() > 0.002 {
                            animating = true;
                        } else {
                            *cur_scale = target_scale;
                        }
                        let scale = *cur_scale;

                        // Continuous macOS-style launch bounce until app starts!
                        let mut bounce_offset = 0.0f32;
                        let mut is_launching = false;
                        if let Some(bounce) = self.launch_bounces.get_mut(&app.id) {
                            const CYCLE_SECS: f32 = 0.62;
                            let elapsed = bounce.started.elapsed().as_secs_f32();
                            if bounce.done.load(Ordering::Acquire) && bounce.finish_at_secs.is_none()
                            {
                                let completed_cycles = (elapsed / CYCLE_SECS).ceil().max(1.0);
                                bounce.finish_at_secs = Some(completed_cycles * CYCLE_SECS);
                            }

                            let finished = bounce
                                .finish_at_secs
                                .map(|end_t| elapsed >= end_t)
                                .unwrap_or(false);

                            if finished {
                                self.launch_bounces.remove(&app.id);
                            } else {
                                is_launching = true;
                                animating = true;
                                let phase = (elapsed % CYCLE_SECS) / CYCLE_SECS;
                                let hop = if phase < 0.75 {
                                    let u = phase / 0.75;
                                    4.0 * u * (1.0 - u)
                                } else {
                                    0.0
                                };
                                let bounce_amp = (icon_size * 0.42).clamp(14.0, 24.0);
                                bounce_offset = hop * bounce_amp;
                            }
                        }

                        // Anchor magnified icon so it expands outward toward screen center!
                        let scaled_size = icon_size * scale;
                        let extra = (scaled_size - icon_size) * 0.5;
                        let lift_vec = match self.config.edge {
                            DockEdge::Bottom => Vec2::new(0.0, -(extra + bounce_offset)),
                            DockEdge::Top => Vec2::new(0.0, extra + bounce_offset),
                            DockEdge::Left => Vec2::new(extra + bounce_offset, 0.0),
                            DockEdge::Right => Vec2::new(-(extra + bounce_offset), 0.0),
                        };
                        let draw_center = base_center + lift_vec;
                        let draw_rect =
                            Rect::from_center_size(draw_center, Vec2::splat(scaled_size));

                        let hit_rect = base_rect.union(draw_rect);
                        let resp = ui.interact(
                            hit_rect,
                            egui::Id::new(("dock_app_icon", app.id)),
                            Sense::click(),
                        );

                        if !self.mouse_passthrough && (resp.hovered() || scale > 1.04) {
                            interactive_rects.push(draw_rect.expand(2.0));
                        }

                        if !self.mouse_passthrough && resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            if self.config.show_labels_on_hover {
                                hovered_tooltip = Some((app.name.clone(), draw_center));
                            }
                        }

                        let tex = self.icon_cache.get_or_load(ctx, app);
                        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                        let tint = if resp.is_pointer_button_down_on() {
                            Color32::from_gray(205)
                        } else {
                            Color32::WHITE
                        };
                        painter.image(tex.id(), draw_rect, uv, tint);

                        // Subtle macOS-style pulsing indicator dot while the app is starting
                        if is_launching {
                            let dot_pos = match self.config.edge {
                                DockEdge::Bottom => Pos2::new(base_center.x, pill_rect.bottom() - 4.5),
                                DockEdge::Top => Pos2::new(base_center.x, pill_rect.top() + 4.5),
                                DockEdge::Left => Pos2::new(pill_rect.left() + 4.5, base_center.y),
                                DockEdge::Right => Pos2::new(pill_rect.right() - 4.5, base_center.y),
                            };
                            painter.circle_filled(dot_pos, 2.5, accent);
                        }

                        // Left click -> launch app (also collapses fan menu if open)
                        if resp.clicked() {
                            self.fan_open = false;
                            app_to_launch = Some((app.id, app.name.clone(), app.path.clone()));
                        }

                        // Right click -> native Windows Explorer context menu (Windows)
                        // or native-style desktop action menu (Linux)
                        #[cfg(windows)]
                        if resp.secondary_clicked() {
                            self.fan_open = false;
                            app_for_context_menu = Some(app.path.clone());
                        }
                        #[cfg(not(windows))]
                        resp.context_menu(|ui| {
                            if ui.button(s.ctx_open).clicked() {
                                app_to_launch = Some((app.id, app.name.clone(), app.path.clone()));
                                ui.close_menu();
                            }
                            if ui.button(s.ctx_open_folder).clicked() {
                                win_shell::open_containing_folder(&app.path);
                                ui.close_menu();
                            }
                            if ui.button(s.ctx_copy_path).clicked() {
                                ui.ctx().copy_text(app.path.clone());
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button(s.ctx_edit).clicked() {
                                self.manager_open = true;
                                self.manager_tab = ManagerTab::Icons;
                                self.editor_draft = Some(AppEditorDraft {
                                    editing_id: Some(app.id),
                                    name: app.name.clone(),
                                    path: app.path.clone(),
                                    custom_icon_path: app.custom_icon_path.clone().unwrap_or_default(),
                                });
                                ui.close_menu();
                            }
                        });
                    }
                }

                if let Some((id, name, path)) = app_to_launch {
                    match win_shell::launch_item(&path) {
                        Ok(done_flag) => {
                            self.launch_bounces.insert(
                                id,
                                LaunchBounce {
                                    started: Instant::now(),
                                    done: done_flag,
                                    finish_at_secs: None,
                                },
                            );
                            animating = true;
                        }
                        Err(err) => {
                            self.set_toast(format!("{name}: {err}"));
                        }
                    }
                }
                #[cfg(windows)]
                if let Some(path) = app_for_context_menu {
                    win_shell::show_windows_context_menu(&path);
                }

                // ============================================================
                // Far-Right Collapsible Gear Button + Radial Fan-Out ("Βεντάλια")
                // Controls hidden inside: Settings, Pin, Minimize, Close
                // ============================================================
                let gear_rect = geom.gear_rect;
                let gear_center = gear_rect.center();

                // 1. Render the 4 fan-out buttons radiating smoothly from the gear
                if self.fan_progress > 0.01 {
                    #[derive(Clone, Copy)]
                    enum FanAction {
                        Settings,
                        Pin,
                        Minimize,
                        Close,
                    }

                    let fan_actions = [
                        FanAction::Settings,
                        FanAction::Pin,
                        FanAction::Minimize,
                        FanAction::Close,
                    ];

                    // Arc angles (in degrees) bloom AWAY from the app icons with clean non-overlapping spacing
                    // Bottom/Top: open to the right of the gear; Left/Right: open below & inward from the gear
                    let angles_deg: [f32; 4] = match self.config.edge {
                        DockEdge::Bottom => [-96.0, -62.0, -28.0, 6.0],
                        DockEdge::Top => [96.0, 62.0, 28.0, -6.0],
                        DockEdge::Left => [-6.0, 28.0, 62.0, 96.0],
                        DockEdge::Right => [-174.0, 152.0, 118.0, 84.0],
                    };

                    let p = self.fan_progress;
                    let ease = 1.0 - (1.0 - p).powi(3);
                    let btn_d = geom.fan_btn_size * (0.45 + 0.55 * ease);
                    let btn_r = btn_d * 0.5;
                    let alpha_scale = p.clamp(0.0, 1.0);

                    // Frosted circular button fill slightly richer than dock pill for crisp legibility
                    let fan_bg_base = Color32::from_rgba_unmultiplied(
                        dock_bg.r(),
                        dock_bg.g(),
                        dock_bg.b(),
                        ((dock_bg.a().max(195) as f32) * alpha_scale) as u8,
                    );

                    for (i, (action, deg)) in
                        fan_actions.into_iter().zip(angles_deg.into_iter()).enumerate()
                    {
                        // Subtle staggered bloom for each petal of the fan
                        let stagger = ((p * 1.25 - i as f32 * 0.06).clamp(0.0, 1.0)).powf(0.75);
                        let rad = deg.to_radians();
                        let offset = Vec2::new(rad.cos(), rad.sin()) * (geom.fan_radius * stagger);
                        let center = gear_center + offset;
                        let brect = Rect::from_center_size(center, Vec2::splat(btn_d));

                        if self.fan_open && self.fan_progress > 0.05 {
                            interactive_circles.push((center, btn_r + 6.0));
                            // Smooth bridge from gear button to each petal so cursor never drops through a gap
                            interactive_circles.push((gear_center.lerp(center, 0.5), btn_r + 6.0));
                        }

                        let resp = ui.interact(
                            brect,
                            egui::Id::new(("dock_fan_btn", i)),
                            if self.fan_open {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );

                        let is_settings_btn = matches!(action, FanAction::Settings);
                        let is_pinned_btn =
                            matches!(action, FanAction::Pin) && self.config.always_on_top;
                        let is_close_btn = matches!(action, FanAction::Close);
                        let is_min_btn = matches!(action, FanAction::Minimize);

                        let fill_col = if is_close_btn && resp.hovered() {
                            Color32::from_rgba_unmultiplied(239, 68, 68, (245.0 * alpha_scale) as u8)
                        } else if is_min_btn && resp.hovered() {
                            Color32::from_rgba_unmultiplied(245, 158, 11, (245.0 * alpha_scale) as u8)
                        } else if is_settings_btn && resp.hovered() {
                            Color32::from_rgba_unmultiplied(16, 185, 129, (240.0 * alpha_scale) as u8)
                        } else if is_pinned_btn {
                            let a = if resp.hovered() { 255.0 } else { 225.0 };
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                (a * alpha_scale) as u8,
                            )
                        } else if resp.hovered() {
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                (190.0 * alpha_scale) as u8,
                            )
                        } else {
                            fan_bg_base
                        };

                        // Soft drop shadow behind floating circular fan button
                        painter.circle_filled(
                            center + Vec2::new(0.0, 1.5),
                            btn_r + 1.0,
                            Color32::from_black_alpha((46.0 * alpha_scale) as u8),
                        );
                        painter.circle_filled(center, btn_r, fill_col);

                        let glyph_col = if resp.hovered() || is_pinned_btn {
                            Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * alpha_scale) as u8)
                        } else {
                            Color32::from_rgba_unmultiplied(
                                control_icon_col.r(),
                                control_icon_col.g(),
                                control_icon_col.b(),
                                ((control_icon_col.a() as f32) * alpha_scale) as u8,
                            )
                        };

                        match action {
                            FanAction::Settings => {
                                icons::paint_settings_icon(painter, brect, glyph_col)
                            }
                            FanAction::Pin => icons::paint_pin_icon(
                                painter,
                                brect,
                                self.config.always_on_top,
                                glyph_col,
                            ),
                            FanAction::Minimize => {
                                icons::paint_minimize_icon(painter, brect, glyph_col)
                            }
                            FanAction::Close => icons::paint_close_icon(painter, brect, glyph_col),
                        }

                        if resp.hovered() && self.fan_open {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            let tip = match action {
                                FanAction::Settings => s.settings_and_icons_tip,
                                FanAction::Pin => {
                                    if self.config.always_on_top {
                                        s.unpin_tip
                                    } else {
                                        s.pin_tip
                                    }
                                }
                                FanAction::Minimize => s.minimize_tip,
                                FanAction::Close => s.close_tip,
                            };
                            hovered_tooltip = Some((tip.to_string(), center));
                        }

                        if resp.clicked() && self.fan_open {
                            match action {
                                FanAction::Settings => {
                                    self.fan_open = false;
                                    self.manager_open = true;
                                }
                                FanAction::Pin => {
                                    self.config.always_on_top = !self.config.always_on_top;
                                    self.save_config();
                                }
                                FanAction::Minimize => {
                                    self.fan_open = false;
                                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                                }
                                FanAction::Close => {
                                    self.fan_open = false;
                                    self.save_config();
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                            }
                        }
                    }
                }

                // 2. Render the main Gear toggle button at the far right / far bottom
                let gear_resp = ui.interact(
                    gear_rect,
                    egui::Id::new("dock_gear_toggle"),
                    Sense::click(),
                );
                let gear_bg = if self.fan_open {
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 220)
                } else if gear_resp.hovered() {
                    control_hover_col
                } else {
                    Color32::TRANSPARENT
                };
                if gear_bg != Color32::TRANSPARENT {
                    painter.circle_filled(gear_center, gear_rect.width() * 0.5, gear_bg);
                }
                let gear_col = if self.fan_open {
                    Color32::WHITE
                } else {
                    control_icon_col
                };
                let gear_angle = self.fan_progress * (std::f32::consts::PI / 3.0);
                icons::paint_gear_icon(painter, gear_rect, gear_angle, gear_col);

                // Subtle green notification badge on the gear icon when a newer version is available
                if has_update_available {
                    let badge_pos = Pos2::new(gear_rect.right() - 4.0, gear_rect.top() + 4.0);
                    painter.circle_filled(badge_pos, 4.2, Color32::from_rgb(16, 185, 129));
                }

                if !self.mouse_passthrough && gear_resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    if !self.fan_open {
                        let tip = if has_update_available {
                            s.update_new_version_tip
                        } else {
                            s.control_menu_tip
                        };
                        hovered_tooltip = Some((tip.to_string(), gear_center));
                    }
                }
                if gear_resp.clicked() {
                    self.fan_open = !self.fan_open;
                    self.needs_reposition = true;
                    animating = true;
                }

                if !self.dragging && !self.mouse_passthrough {
                    if let Some((label, anchor)) = hovered_tooltip {
                    // ========================================================
                    // Crisp Floating macOS Tooltip Pill
                    // ========================================================
                    let font = FontId::proportional(12.5);
                    if horizontal {
                        let galley = painter.layout_no_wrap(label, font, tooltip_text);
                        let pad = Vec2::new(16.0, 7.0);
                        let tip_size = galley.size() + pad;
                        let tip_y = match self.config.edge {
                            DockEdge::Bottom => {
                                let base_top = if self.fan_open && anchor.y < pill_rect.top() {
                                    anchor.y - geom.fan_btn_size * 0.5
                                } else {
                                    pill_rect.top() - geom.mag_extra * 0.65
                                };
                                (base_top - tip_size.y * 0.5 - 6.0).max(tip_size.y * 0.5 + 2.0)
                            }
                            DockEdge::Top => {
                                let base_bot = if self.fan_open && anchor.y > pill_rect.bottom() {
                                    anchor.y + geom.fan_btn_size * 0.5
                                } else {
                                    pill_rect.bottom() + geom.mag_extra * 0.65
                                };
                                (base_bot + tip_size.y * 0.5 + 6.0)
                                    .min(full_rect.bottom() - tip_size.y * 0.5 - 2.0)
                            }
                            _ => anchor.y,
                        };
                        let half_w = tip_size.x * 0.5;
                        let tip_x = anchor.x.clamp(half_w + 4.0, (full_rect.width() - half_w - 4.0).max(half_w + 4.0));
                        let tip_rect = Rect::from_center_size(Pos2::new(tip_x, tip_y), tip_size);

                        painter.rect_filled(tip_rect, CornerRadius::same(8), tooltip_bg);
                        painter.galley(
                            Pos2::new(
                                tip_rect.center().x - galley.size().x * 0.5,
                                tip_rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            tooltip_text,
                        );
                    } else {
                        // Vertical dock: render clean wrapped label above the pill so window stays narrow!
                        let max_wrap_w = (full_rect.width() - 14.0).max(52.0);
                        let galley = painter.layout(label, font, tooltip_text, max_wrap_w);
                        let pad = Vec2::new(12.0, 6.0);
                        let tip_size = galley.size() + pad;
                        let tip_center = Pos2::new(
                            pill_rect.center().x.clamp(
                                tip_size.x * 0.5 + 3.0,
                                (full_rect.width() - tip_size.x * 0.5 - 3.0).max(tip_size.x * 0.5 + 3.0),
                            ),
                            (pill_rect.top() - tip_size.y * 0.5 - 6.0).max(tip_size.y * 0.5 + 2.0),
                        );
                        let tip_rect = Rect::from_center_size(tip_center, tip_size);
                        painter.rect_filled(tip_rect, CornerRadius::same(8), tooltip_bg);
                        painter.galley(
                            Pos2::new(
                                tip_rect.center().x - galley.size().x * 0.5,
                                tip_rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            tooltip_text,
                        );
                    }
                    }
                }

                // Subtle error/info toast if any
                if let Some((msg, when)) = &self.status_toast {
                    if when.elapsed().as_secs_f32() < 3.5 {
                        animating = true;
                        let galley = painter.layout_no_wrap(
                            msg.clone(),
                            FontId::proportional(11.5),
                            Color32::WHITE,
                        );
                        let r = Rect::from_center_size(
                            Pos2::new(pill_rect.center().x, pill_rect.center().y),
                            galley.size() + Vec2::new(18.0, 8.0),
                        );
                        painter.rect_filled(r, CornerRadius::same(8), Color32::from_rgba_unmultiplied(15, 23, 42, 235));
                        painter.galley(
                            Pos2::new(r.center().x - galley.size().x * 0.5, r.center().y - galley.size().y * 0.5),
                            galley,
                            Color32::WHITE,
                        );
                    } else {
                        self.status_toast = None;
                    }
                }
            });

        self.update_drag_to_edge(ctx, &geom);

        // Publish exact physical screen interactive regions for the Win32 click-through watcher
        let ppp = ctx.pixels_per_point().max(0.5);
        let origin = win_shell::get_client_origin()
            .map(|(x, y)| Pos2::new(x as f32, y as f32))
            .or_else(|| self.last_applied_pos.map(|p| Pos2::new(p.x * ppp, p.y * ppp)));

        if let Some(orig) = origin {
            let rects = interactive_rects
                .into_iter()
                .map(|r| ScreenRect {
                    left: orig.x + r.left() * ppp,
                    top: orig.y + r.top() * ppp,
                    right: orig.x + r.right() * ppp,
                    bottom: orig.y + r.bottom() * ppp,
                })
                .collect();
            let circles = interactive_circles
                .into_iter()
                .map(|(c, r)| ScreenCircle {
                    cx: orig.x + c.x * ppp,
                    cy: orig.y + c.y * ppp,
                    radius: r * ppp,
                })
                .collect();

            win_shell::update_interactive_regions(InteractiveRegions {
                rects,
                circles,
                force_interactive: self.dragging || drag_hovering,
            });

            // Sync immediately if regions shifted under the cursor (e.g. after resize/move/fan toggle)
            let updated_pass =
                !self.dragging && !drag_hovering && win_shell::wants_mouse_passthrough();
            if self.mouse_passthrough != updated_pass {
                self.mouse_passthrough = updated_pass;
                ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(updated_pass));
            }
        }

        if animating {
            ctx.request_repaint();
        }
    }

    fn render_manager_viewport(&mut self, ctx: &egui::Context) {
        if !self.manager_open {
            return;
        }

        let s = i18n::tr(self.config.language);
        let viewport_id = ViewportId::from_hash_of("my_ribbon_manager_window");
        let builder = ViewportBuilder::default()
            .with_title(s.manager_title)
            .with_inner_size([620.0, 610.0])
            .with_min_inner_size([480.0, 440.0])
            .with_decorations(true)
            .with_transparent(false)
            .with_icon(icons::generate_window_icon());

        let mut close_requested = false;
        let root_ctx = ctx.clone();

        ctx.show_viewport_immediate(viewport_id, builder, |child_ctx, _class| {
            let s = i18n::tr(self.config.language);
            let visuals = match self.config.theme_mode {
                ThemeMode::Dark => egui::Visuals::dark(),
                ThemeMode::Light => egui::Visuals::light(),
            };
            child_ctx.set_visuals(visuals);

            if child_ctx.input(|i| i.viewport().close_requested()) {
                close_requested = true;
            }

            let dropped = child_ctx.input(|i| i.raw.dropped_files.clone());
            if !dropped.is_empty() {
                for file in dropped {
                    if let Some(path) = file.path {
                        let raw = path.to_string_lossy().to_string();
                        let resolved = win_shell::resolve_shortcut_target(&raw);
                        self.config.add_app(
                            resolved.name,
                            resolved.path,
                            resolved.custom_icon_path,
                        );
                    }
                }
                self.save_config();
                self.needs_reposition = true;
            }

            egui::TopBottomPanel::top("manager_header")
                .frame(
                    egui::Frame::NONE
                        .fill(child_ctx.style().visuals.panel_fill)
                        .inner_margin(egui::Margin::symmetric(16, 12)),
                )
                .show(child_ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("myRibbon");
                        ui.add_space(12.0);
                        ui.selectable_value(&mut self.manager_tab, ManagerTab::Icons, s.tab_icons);
                        ui.selectable_value(
                            &mut self.manager_tab,
                            ManagerTab::Appearance,
                            s.tab_appearance,
                        );
                    });

                    let upd = self.current_update_state();
                    match upd {
                        UpdateState::Available(info) => {
                            ui.add_space(8.0);
                            egui::Frame::NONE
                                .fill(Color32::from_rgba_unmultiplied(16, 185, 129, 34))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.strong(format!(
                                            "{} v{}  (v{})",
                                            s.update_available_prefix,
                                            info.version,
                                            updater::CURRENT_VERSION
                                        ));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.button(s.btn_open_release).clicked() {
                                                    let _ = win_shell::launch_item(&info.html_url);
                                                }
                                                if ui.button(s.btn_update_now).clicked() {
                                                    updater::download_and_install_async(
                                                        info.clone(),
                                                        self.update_state.clone(),
                                                        root_ctx.clone(),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        UpdateState::Downloading(info) => {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(format!("{} v{}", s.update_downloading, info.version));
                            });
                        }
                        UpdateState::Installing => {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(s.update_installing);
                            });
                        }
                        _ => {}
                    }
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::NONE
                        .fill(child_ctx.style().visuals.window_fill)
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(child_ctx, |ui| match self.manager_tab {
                    ManagerTab::Icons => self.render_icons_tab(ui, child_ctx),
                    ManagerTab::Appearance => self.render_appearance_tab(ui, &root_ctx),
                });
        });

        if close_requested {
            self.manager_open = false;
            self.editor_draft = None;
        }
    }

    fn render_icons_tab(&mut self, ui: &mut egui::Ui, child_ctx: &egui::Context) {
        let s = i18n::tr(self.config.language);
        let mut changed = false;

        ui.horizontal(|ui| {
            if ui.button(s.btn_add_app).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title(s.dlg_pick_app_title)
                    .add_filter(
                        s.dlg_filter_apps,
                        &["lnk", "exe", "bat", "cmd", "url", "msi", "desktop", "AppImage", "sh"],
                    )
                    .add_filter(s.dlg_filter_all, &["*"])
                    .pick_file()
                {
                    let raw = path.to_string_lossy().to_string();
                    let resolved = win_shell::resolve_shortcut_target(&raw);
                    self.editor_draft = Some(AppEditorDraft {
                        editing_id: None,
                        name: resolved.name,
                        path: resolved.path,
                        custom_icon_path: resolved.custom_icon_path.unwrap_or_default(),
                    });
                }
            }

            if ui
                .button(s.btn_add_separator)
                .on_hover_text(s.btn_add_separator_tip)
                .clicked()
            {
                self.config.add_separator();
                changed = true;
            }

            if ui.button(s.btn_manual_add).clicked() {
                self.editor_draft = Some(AppEditorDraft::default());
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(s.btn_import_taskbar)
                    .on_hover_text(s.btn_import_taskbar_tip)
                    .clicked()
                {
                    let defaults = AppConfig::default();
                    self.config.apps = defaults.apps;
                    self.config.next_id = defaults.next_id;
                    self.editor_draft = None;
                    changed = true;
                }
            });
        });

        ui.add_space(4.0);
        ui.label(egui::RichText::new(s.icons_hint).small().weak());
        ui.add_space(10.0);

        // Inline Add / Edit Form
        if let Some(mut draft) = self.editor_draft.clone() {
            let mut close_draft = false;
            let mut commit_draft = false;

            egui::Frame::group(ui.style())
                .inner_margin(egui::Margin::same(12))
                .corner_radius(CornerRadius::same(10))
                .show(ui, |ui| {
                    let title = if draft.editing_id.is_some() {
                        s.edit_app_title
                    } else {
                        s.new_app_title
                    };
                    ui.strong(title);
                    ui.add_space(6.0);

                    egui::Grid::new("app_editor_grid")
                        .num_columns(2)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(s.label_name);
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.name)
                                    .desired_width(360.0)
                                    .hint_text(s.hint_name),
                            );
                            ui.end_row();

                            ui.label(s.label_path);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.path)
                                        .desired_width(290.0)
                                        .hint_text(s.hint_path),
                                );
                                if ui.button(s.btn_browse).clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .set_title(s.dlg_pick_app_title)
                                        .add_filter(
                                            s.dlg_filter_apps,
                                            &["lnk", "exe", "bat", "cmd", "url", "desktop", "AppImage", "sh"],
                                        )
                                        .add_filter(s.dlg_filter_all, &["*"])
                                        .pick_file()
                                    {
                                        let raw = p.to_string_lossy().to_string();
                                        let resolved = win_shell::resolve_shortcut_target(&raw);
                                        if draft.name.trim().is_empty() {
                                            draft.name = resolved.name;
                                        }
                                        draft.path = resolved.path;
                                        if draft.custom_icon_path.trim().is_empty() {
                                            if let Some(ic) = resolved.custom_icon_path {
                                                draft.custom_icon_path = ic;
                                            }
                                        }
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label(s.label_custom_icon);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.custom_icon_path)
                                        .desired_width(235.0)
                                        .hint_text(s.hint_custom_icon),
                                );
                                if ui.button(s.btn_choose).clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .set_title(s.dlg_pick_icon_title)
                                        .add_filter(
                                            s.dlg_filter_icons,
                                            &["png", "ico", "svg", "jpg", "jpeg", "webp", "bmp", "exe"],
                                        )
                                        .pick_file()
                                    {
                                        draft.custom_icon_path = p.to_string_lossy().to_string();
                                    }
                                }
                                if !draft.custom_icon_path.is_empty()
                                    && ui.button(s.btn_auto).clicked()
                                {
                                    draft.custom_icon_path.clear();
                                }
                            });
                            ui.end_row();
                        });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let valid = !draft.path.trim().is_empty();
                        if ui
                            .add_enabled(valid, egui::Button::new(s.btn_save))
                            .clicked()
                        {
                            commit_draft = true;
                        }
                        if ui.button(s.btn_cancel).clicked() {
                            close_draft = true;
                        }
                    });
                });

            if commit_draft {
                let final_name = if draft.name.trim().is_empty() {
                    Path::new(draft.path.trim())
                        .file_stem()
                        .map(|st| st.to_string_lossy().to_string())
                        .unwrap_or_else(|| "App".to_string())
                } else {
                    draft.name.trim().to_string()
                };
                let custom_icon = if draft.custom_icon_path.trim().is_empty() {
                    None
                } else {
                    Some(draft.custom_icon_path.trim().to_string())
                };

                if let Some(edit_id) = draft.editing_id {
                    if let Some(entry) = self.config.apps.iter_mut().find(|a| a.id == edit_id) {
                        entry.name = final_name;
                        entry.path = draft.path.trim().to_string();
                        entry.custom_icon_path = custom_icon;
                    }
                    self.icon_cache.invalidate(edit_id);
                } else {
                    self.config
                        .add_app(final_name, draft.path.trim().to_string(), custom_icon);
                }
                self.editor_draft = None;
                changed = true;
            } else if close_draft {
                self.editor_draft = None;
            } else {
                self.editor_draft = Some(draft);
            }

            ui.add_space(10.0);
        }

        // Scrollable list of current ribbon icons
        let mut move_up: Option<usize> = None;
        let mut move_down: Option<usize> = None;
        let mut remove_idx: Option<usize> = None;
        let mut edit_entry: Option<AppEntry> = None;

        let total = self.config.apps.len();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if total == 0 {
                    ui.vertical_centered(|ui| {
                        ui.add_space(32.0);
                        ui.label(s.empty_apps_msg);
                    });
                }

                for (idx, app) in self.config.apps.iter().enumerate() {
                    egui::Frame::group(ui.style())
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .corner_radius(CornerRadius::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if app.is_separator {
                                    ui.label(
                                        egui::RichText::new(s.separator_row_label)
                                            .weak()
                                            .italics(),
                                    );
                                } else {
                                    let tex = self.icon_cache.get_or_load(child_ctx, app);
                                    ui.image((tex.id(), Vec2::splat(34.0)));
                                    ui.add_space(6.0);

                                    ui.vertical(|ui| {
                                        ui.strong(&app.name);
                                        let exists = app.path.len() >= 6
                                            && app.path[..6].eq_ignore_ascii_case("shell:")
                                            || Path::new(&app.path).exists();
                                        let path_text = egui::RichText::new(&app.path).small();
                                        if exists {
                                            ui.label(path_text.weak());
                                        } else {
                                            ui.label(path_text.color(Color32::from_rgb(239, 68, 68)));
                                        }
                                    });
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .button(s.btn_delete)
                                            .on_hover_text(s.btn_delete_tip)
                                            .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                        if !app.is_separator && ui.button(s.btn_edit).clicked() {
                                            edit_entry = Some(app.clone());
                                        }
                                        if ui
                                            .add_enabled(idx + 1 < total, egui::Button::new("▼"))
                                            .on_hover_text(s.tip_move_down)
                                            .clicked()
                                        {
                                            move_down = Some(idx);
                                        }
                                        if ui
                                            .add_enabled(idx > 0, egui::Button::new("▲"))
                                            .on_hover_text(s.tip_move_up)
                                            .clicked()
                                        {
                                            move_up = Some(idx);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(6.0);
                }
            });

        if let Some(i) = move_up {
            self.config.apps.swap(i, i - 1);
            changed = true;
        }
        if let Some(i) = move_down {
            self.config.apps.swap(i, i + 1);
            changed = true;
        }
        if let Some(i) = remove_idx {
            let removed = self.config.apps.remove(i);
            self.icon_cache.invalidate(removed.id);
            changed = true;
        }
        if let Some(app) = edit_entry {
            self.editor_draft = Some(AppEditorDraft {
                editing_id: Some(app.id),
                name: app.name,
                path: app.path,
                custom_icon_path: app.custom_icon_path.unwrap_or_default(),
            });
        }

        if changed {
            self.save_config();
            self.needs_reposition = true;
        }
    }

    fn render_appearance_tab(&mut self, ui: &mut egui::Ui, root_ctx: &egui::Context) {
        let lang = self.config.language;
        let s = i18n::tr(lang);
        let mut changed = false;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 0. Language & Automatic Updates
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius::same(10))
                    .show(ui, |ui| {
                        ui.strong(s.sec_language_updates);
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(s.label_language);
                            for candidate in [Language::Greek, Language::English] {
                                if ui
                                    .selectable_label(
                                        self.config.language == candidate,
                                        candidate.display_name(),
                                    )
                                    .clicked()
                                {
                                    self.config.language = candidate;
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(6.0);
                        if ui
                            .checkbox(&mut self.config.auto_check_updates, s.chk_auto_updates)
                            .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(4.0);
                        let upd = self.current_update_state();
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} v{}",
                                    s.current_version_label,
                                    updater::CURRENT_VERSION
                                ))
                                .small()
                                .weak(),
                            );
                            ui.add_space(8.0);
                            let busy = matches!(
                                upd,
                                UpdateState::Checking
                                    | UpdateState::Downloading(_)
                                    | UpdateState::Installing
                            );
                            if ui
                                .add_enabled(!busy, egui::Button::new(s.btn_check_updates))
                                .clicked()
                            {
                                updater::check_for_updates_async(
                                    self.update_state.clone(),
                                    root_ctx.clone(),
                                    false,
                                );
                            }

                            match upd {
                                UpdateState::Checking => {
                                    ui.spinner();
                                    ui.label(s.update_checking);
                                }
                                UpdateState::UpToDate => {
                                    ui.label(
                                        egui::RichText::new(s.update_up_to_date)
                                            .color(Color32::from_rgb(16, 185, 129)),
                                    );
                                }
                                UpdateState::Available(info) => {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} v{}",
                                            s.update_available_prefix, info.version
                                        ))
                                        .strong()
                                        .color(Color32::from_rgb(16, 185, 129)),
                                    );
                                }
                                UpdateState::Error(err) => {
                                    ui.label(
                                        egui::RichText::new(err)
                                            .small()
                                            .color(Color32::from_rgb(239, 68, 68)),
                                    );
                                }
                                _ => {}
                            }
                        });
                    });

                ui.add_space(10.0);

                // 1. Screen Edge & Pinning
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius::same(10))
                    .show(ui, |ui| {
                        ui.strong(s.sec_position);
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            for edge in [
                                DockEdge::Bottom,
                                DockEdge::Top,
                                DockEdge::Left,
                                DockEdge::Right,
                            ] {
                                if ui
                                    .selectable_label(self.config.edge == edge, edge.label(lang))
                                    .clicked()
                                {
                                    self.config.edge = edge;
                                    changed = true;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(s.position_drag_hint).small().weak());
                        ui.add_space(6.0);
                        if ui
                            .checkbox(&mut self.config.always_on_top, s.chk_always_on_top)
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(&mut self.config.show_labels_on_hover, s.chk_hover_labels)
                            .changed()
                        {
                            changed = true;
                        }
                    });

                ui.add_space(10.0);

                // 2. Icon Size & Geometry
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius::same(10))
                    .show(ui, |ui| {
                        ui.strong(s.sec_size_shape);
                        ui.add_space(6.0);

                        egui::Grid::new("size_grid")
                            .num_columns(2)
                            .spacing([12.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(s.label_icon_size);
                                ui.horizontal(|ui| {
                                    if ui.button(" − ").clicked() {
                                        self.config.icon_size =
                                            (self.config.icon_size - 4.0).clamp(28.0, 96.0);
                                        changed = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Slider::new(&mut self.config.icon_size, 28.0..=96.0)
                                                .suffix(" px")
                                                .step_by(2.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    if ui.button(" + ").clicked() {
                                        self.config.icon_size =
                                            (self.config.icon_size + 4.0).clamp(28.0, 96.0);
                                        changed = true;
                                    }
                                });
                                ui.end_row();

                                ui.label(s.label_magnification);
                                if ui
                                    .add(
                                        egui::Slider::new(&mut self.config.magnification, 1.0..=1.5)
                                            .suffix("×")
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();

                                ui.label(s.label_corner_radius);
                                if ui
                                    .add(
                                        egui::Slider::new(&mut self.config.corner_radius, 6.0..=36.0)
                                            .suffix(" px")
                                            .step_by(1.0),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();

                                ui.label(s.label_edge_margin);
                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.config.margin_from_edge,
                                            0.0..=40.0,
                                        )
                                        .suffix(" px")
                                        .step_by(1.0),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();
                            });

                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(s.ctrl_scroll_hint).small().weak());
                    });

                ui.add_space(10.0);

                // 3. Dark / Light Mode & Custom Colors
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius::same(10))
                    .show(ui, |ui| {
                        ui.strong(s.sec_theme_colors);
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(s.label_mode);
                            if ui
                                .selectable_label(
                                    self.config.theme_mode == ThemeMode::Dark,
                                    "Dark Mode",
                                )
                                .clicked()
                            {
                                self.config.theme_mode = ThemeMode::Dark;
                                changed = true;
                            }
                            if ui
                                .selectable_label(
                                    self.config.theme_mode == ThemeMode::Light,
                                    "Light Mode",
                                )
                                .clicked()
                            {
                                self.config.theme_mode = ThemeMode::Light;
                                changed = true;
                            }
                        });

                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(s.label_presets).small().weak());
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("macOS Dark").clicked() {
                                self.config.theme_mode = ThemeMode::Dark;
                                self.config.dark_palette = ThemePalette::default_dark();
                                changed = true;
                            }
                            if ui.button("macOS Light").clicked() {
                                self.config.theme_mode = ThemeMode::Light;
                                self.config.light_palette = ThemePalette::default_light();
                                changed = true;
                            }
                            if ui.button("Midnight Blue").clicked() {
                                self.config.theme_mode = ThemeMode::Dark;
                                self.config.dark_palette = ThemePalette::midnight_blue();
                                changed = true;
                            }
                            if ui.button("Emerald Glass").clicked() {
                                self.config.theme_mode = ThemeMode::Dark;
                                self.config.dark_palette = ThemePalette::emerald_glass();
                                changed = true;
                            }
                            if ui.button("Warm Sand").clicked() {
                                self.config.theme_mode = ThemeMode::Light;
                                self.config.light_palette = ThemePalette::warm_sand_light();
                                changed = true;
                            }
                        });

                        ui.add_space(10.0);
                        let mode_label = match self.config.theme_mode {
                            ThemeMode::Dark => s.label_colors_dark,
                            ThemeMode::Light => s.label_colors_light,
                        };
                        ui.label(mode_label);
                        ui.add_space(4.0);

                        let pal = self.config.active_palette_mut();
                        egui::Grid::new("palette_grid")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(s.label_opacity);
                                let mut opacity_pct = (pal.dock_bg[3] as f32 / 255.0) * 100.0;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut opacity_pct, 10.0..=95.0)
                                            .suffix("%")
                                            .step_by(1.0),
                                    )
                                    .changed()
                                {
                                    pal.dock_bg[3] = ((opacity_pct / 100.0) * 255.0).round() as u8;
                                    changed = true;
                                }
                                ui.end_row();

                                if color_row(ui, s.label_dock_bg, &mut pal.dock_bg) {
                                    changed = true;
                                }
                                if color_row(ui, s.label_accent, &mut pal.accent) {
                                    changed = true;
                                }
                                if color_row(ui, s.label_control_icons, &mut pal.control_icon) {
                                    changed = true;
                                }
                                if color_row(ui, s.label_tooltip_bg, &mut pal.tooltip_bg) {
                                    changed = true;
                                }
                                if color_row(ui, s.label_tooltip_text, &mut pal.tooltip_text) {
                                    changed = true;
                                }
                            });

                        ui.add_space(8.0);
                        if ui.button(s.btn_reset_colors).clicked() {
                            match self.config.theme_mode {
                                ThemeMode::Dark => {
                                    self.config.dark_palette = ThemePalette::default_dark();
                                }
                                ThemeMode::Light => {
                                    self.config.light_palette = ThemePalette::default_light();
                                }
                            }
                            changed = true;
                        }
                    });
            });

        if changed {
            self.save_config();
            self.needs_reposition = true;
        }
    }
}

fn color_row(ui: &mut egui::Ui, label: &str, rgba: &mut [u8; 4]) -> bool {
    ui.label(label);
    let mut col = rgba_to_color32(*rgba);
    let changed = ui.color_edit_button_srgba(&mut col).changed();
    if changed {
        *rgba = color32_to_rgba(col);
    }
    ui.end_row();
    changed
}

impl eframe::App for RibbonApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_dock(ctx);
        self.render_manager_viewport(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.config.save();
    }
}

// ============================================================================
// Dock Layout & Screen Edge Geometry Math
// ============================================================================

fn compute_dock_geometry(config: &AppConfig, fan_active: bool) -> DockGeometry {
    let horizontal = config.edge.is_horizontal();
    let icon_size = config.icon_size.clamp(28.0, 96.0);
    let icon_gap = (icon_size * 0.20).clamp(6.0, 16.0);
    let pill_pad = (icon_size * 0.22).clamp(8.0, 16.0);
    let sep_slot_width = 12.0_f32;
    let mag_extra = (icon_size * (config.magnification - 1.0)).ceil().max(4.0);
    let bounce_headroom = (icon_size * 0.42).clamp(14.0, 24.0);

    let fan_radius = (icon_size * 1.15).clamp(56.0, 68.0);
    let fan_btn_size = 30.0_f32;

    let mut anim_headroom = (mag_extra + bounce_headroom * 0.75).max(bounce_headroom + 6.0);
    if fan_active {
        // Ensure full fan arc + button radius fits cleanly inward without moving pill_rect
        let fan_inward = (fan_radius + fan_btn_size * 0.5 - icon_size * 0.5).max(0.0) + 12.0;
        anim_headroom = anim_headroom.max(fan_inward);
    }

    let apps_span = if config.apps.is_empty() {
        icon_size
    } else {
        let mut total = 0.0_f32;
        for (i, entry) in config.apps.iter().enumerate() {
            if i > 0 {
                total += icon_gap;
            }
            total += if entry.is_separator {
                sep_slot_width
            } else {
                icon_size
            };
        }
        total
    };

    // Single sleek gear button at the far right (horizontal) or far bottom (vertical)
    let gear_size = (icon_size * 0.68).clamp(26.0, 36.0);
    let grip_main = 16.0f32;
    let grip_gap = 8.0f32;
    let divider_pad = 10.0f32;

    let pill_main = pill_pad
        + grip_main
        + grip_gap
        + apps_span
        + divider_pad * 2.0
        + 1.5
        + gear_size
        + pill_pad;

    let pill_cross = icon_size.max(gear_size) + pill_pad * 2.0;
    let shadow_margin = 8.0f32;

    if horizontal {
        let inward_headroom = anim_headroom + 34.0;
        let left_margin = 28.0f32;
        let right_margin = if fan_active {
            fan_radius + fan_btn_size + 18.0
        } else {
            28.0f32
        };

        let win_w = pill_main + left_margin + right_margin;
        let win_h = pill_cross + inward_headroom + shadow_margin;

        let pill_top = match config.edge {
            DockEdge::Bottom => inward_headroom,
            DockEdge::Top => shadow_margin,
            _ => unreachable!(),
        };
        let pill_rect = Rect::from_min_size(
            Pos2::new(left_margin, pill_top),
            Vec2::new(pill_main, pill_cross),
        );

        let grip_rect = Rect::from_min_size(
            Pos2::new(pill_rect.left() + pill_pad, pill_rect.center().y - 14.0),
            Vec2::new(grip_main, 28.0),
        );

        let apps_x = grip_rect.right() + grip_gap;
        let apps_y = pill_rect.center().y - icon_size * 0.5;
        let apps_origin = Pos2::new(apps_x, apps_y);

        let div_x = apps_x + apps_span + divider_pad;
        let divider_a = Pos2::new(div_x, pill_rect.top() + pill_pad * 0.9);
        let divider_b = Pos2::new(div_x, pill_rect.bottom() - pill_pad * 0.9);

        let gear_x = div_x + 1.5 + divider_pad;
        let gear_y = pill_rect.center().y - gear_size * 0.5;
        let gear_rect = Rect::from_min_size(Pos2::new(gear_x, gear_y), Vec2::splat(gear_size));

        DockGeometry {
            window_size: Vec2::new(win_w.ceil(), win_h.ceil()),
            pill_rect,
            grip_rect,
            apps_origin,
            divider_a,
            divider_b,
            gear_rect,
            icon_gap,
            sep_slot_width,
            mag_extra,
            fan_radius,
            fan_btn_size,
        }
    } else {
        // Vertical dock (Left or Right)
        let inward_headroom = anim_headroom + 14.0;
        let top_tooltip_margin = 44.0f32;
        let bottom_margin = if fan_active {
            fan_radius + fan_btn_size + 18.0
        } else {
            shadow_margin
        };

        let win_w = (pill_cross + inward_headroom + shadow_margin).max(96.0);
        let win_h = pill_main + top_tooltip_margin + bottom_margin;

        let pill_left = match config.edge {
            DockEdge::Left => shadow_margin,
            DockEdge::Right => win_w - shadow_margin - pill_cross,
            _ => unreachable!(),
        };
        let pill_rect = Rect::from_min_size(
            Pos2::new(pill_left, top_tooltip_margin),
            Vec2::new(pill_cross, pill_main),
        );

        let grip_rect = Rect::from_min_size(
            Pos2::new(pill_rect.center().x - 14.0, pill_rect.top() + pill_pad),
            Vec2::new(28.0, grip_main),
        );

        let apps_x = pill_rect.center().x - icon_size * 0.5;
        let apps_y = grip_rect.bottom() + grip_gap;
        let apps_origin = Pos2::new(apps_x, apps_y);

        let div_y = apps_y + apps_span + divider_pad;
        let divider_a = Pos2::new(pill_rect.left() + pill_pad * 0.9, div_y);
        let divider_b = Pos2::new(pill_rect.right() - pill_pad * 0.9, div_y);

        let gear_x = pill_rect.center().x - gear_size * 0.5;
        let gear_y = div_y + 1.5 + divider_pad;
        let gear_rect = Rect::from_min_size(Pos2::new(gear_x, gear_y), Vec2::splat(gear_size));

        DockGeometry {
            window_size: Vec2::new(win_w.ceil(), win_h.ceil()),
            pill_rect,
            grip_rect,
            apps_origin,
            divider_a,
            divider_b,
            gear_rect,
            icon_gap,
            sep_slot_width,
            mag_extra,
            fan_radius,
            fan_btn_size,
        }
    }
}

fn compute_docked_outer_position(
    mon: MonitorWorkArea,
    edge: DockEdge,
    margin: f32,
    geom: &DockGeometry,
    pixels_per_point: f32,
) -> Pos2 {
    let mon_left = mon.left as f32 / pixels_per_point;
    let mon_top = mon.top as f32 / pixels_per_point;
    let mon_right = mon.right as f32 / pixels_per_point;
    let mon_bottom = mon.bottom as f32 / pixels_per_point;

    let mon_cx = (mon_left + mon_right) * 0.5;
    let mon_cy = (mon_top + mon_bottom) * 0.5;

    let pill = geom.pill_rect;

    // Position the outer window so the visual pill itself sits cleanly at `margin` from the edge
    match edge {
        DockEdge::Bottom => {
            let x = mon_cx - pill.center().x;
            let y = mon_bottom - margin - pill.bottom();
            Pos2::new(x.round(), y.round())
        }
        DockEdge::Top => {
            let x = mon_cx - pill.center().x;
            let y = mon_top + margin - pill.top();
            Pos2::new(x.round(), y.round())
        }
        DockEdge::Left => {
            let x = mon_left + margin - pill.left();
            let y = mon_cy - pill.center().y;
            Pos2::new(x.round(), y.round())
        }
        DockEdge::Right => {
            let x = mon_right - margin - pill.right();
            let y = mon_cy - pill.center().y;
            Pos2::new(x.round(), y.round())
        }
    }
}
