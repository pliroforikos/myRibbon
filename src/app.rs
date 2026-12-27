use crate::config::{
    AppConfig, AppEntry, DockEdge, ThemeMode, ThemePalette, color32_to_rgba, rgba_to_color32,
};
use crate::icons::{self, IconCache};
use crate::win_shell::{self, MonitorWorkArea};
use egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId, WindowLevel,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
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
    controls_origin: Pos2,
    control_btn_size: f32,
    control_gap: f32,
    controls_two_tier: bool,
    icon_gap: f32,
    mag_extra: f32,
}

pub struct RibbonApp {
    config: AppConfig,
    icon_cache: IconCache,

    // Smooth per-app hover scale & macOS launch bounce animation
    icon_scales: HashMap<u64, f32>,
    launch_bounces: HashMap<u64, LaunchBounce>,

    // Drag-to-edge state
    dragging: bool,
    drag_grab_offset: Vec2,
    drag_snap_target: Option<DockEdge>,
    active_monitor: MonitorWorkArea,

    // Window sync state
    last_applied_size: Option<Vec2>,
    last_applied_pos: Option<Pos2>,
    last_applied_top: Option<bool>,
    needs_reposition: bool,

    // Secondary manager window (Icon Editor & Appearance Settings)
    manager_open: bool,
    manager_tab: ManagerTab,
    editor_draft: Option<AppEditorDraft>,
    status_toast: Option<(String, Instant)>,
}

impl RibbonApp {
    pub fn new(config: AppConfig) -> Self {
        let primary = win_shell::get_primary_monitor_work_area();
        Self {
            config,
            icon_cache: IconCache::default(),
            icon_scales: HashMap::new(),
            launch_bounces: HashMap::new(),
            dragging: false,
            drag_grab_offset: Vec2::ZERO,
            drag_snap_target: None,
            active_monitor: primary,
            last_applied_size: None,
            last_applied_pos: None,
            last_applied_top: None,
            needs_reposition: true,
            manager_open: false,
            manager_tab: ManagerTab::Icons,
            editor_draft: None,
            status_toast: None,
        }
    }

    pub fn initial_window_size(config: &AppConfig) -> Vec2 {
        compute_dock_geometry(config).window_size
    }

    fn save_config(&mut self) {
        if let Err(e) = self.config.save() {
            self.set_toast(format!("Σφάλμα αποθήκευσης: {e}"));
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
                        top: 0,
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
            self.needs_reposition = false;
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let mut added = 0usize;
        for file in dropped {
            if let Some(path) = file.path {
                let path_str = path.to_string_lossy().to_string();
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Εφαρμογή".to_string());
                self.config.add_app(name, path_str, None);
                added += 1;
            }
        }
        if added > 0 {
            self.save_config();
            self.needs_reposition = true;
            self.set_toast(format!("Προστέθηκαν {added} εφαρμογές στο Ribbon"));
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
            let next_geom = compute_dock_geometry(&self.config);
            self.sync_window_geometry(ctx, &next_geom);
        } else {
            ctx.request_repaint();
            let _ = geom;
        }
    }

    fn render_dock(&mut self, ctx: &egui::Context) {
        let geom = compute_dock_geometry(&self.config);
        self.sync_window_geometry(ctx, &geom);
        self.handle_dropped_files(ctx);
        self.handle_ctrl_scroll_resize(ctx);

        let palette = self.config.active_palette().clone();
        let dock_bg = rgba_to_color32(palette.dock_bg);
        let accent = rgba_to_color32(palette.accent);
        let control_icon_col = rgba_to_color32(palette.control_icon);
        let control_hover_col = rgba_to_color32(palette.control_hover);
        let tooltip_bg = rgba_to_color32(palette.tooltip_bg);
        let tooltip_text = rgba_to_color32(palette.tooltip_text);

        let mut hovered_tooltip: Option<(String, Pos2)> = None;
        let mut animating = self.dragging;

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

                // Drag interaction ONLY on the dedicated drag grip (6 dots) so clicking icons never triggers accidental drag!
                let grip_resp = ui.interact(
                    geom.grip_rect.expand(4.0),
                    egui::Id::new("dock_drag_grip"),
                    Sense::click_and_drag(),
                );

                if grip_resp.hovered() || self.dragging {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
                if grip_resp.drag_started() {
                    if win_shell::get_cursor_pos().is_some() {
                        self.dragging = true;
                        if let Some(ptr) = ctx.pointer_interact_pos() {
                            self.drag_grab_offset = ptr.to_vec2();
                        } else {
                            self.drag_grab_offset = pill_rect.center().to_vec2();
                        }
                    } else {
                        // Wayland fallback where global cursor position isn't exposed
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                }
                if grip_resp.hovered() && !self.dragging {
                    hovered_tooltip = Some((
                        "Σύρετε σε οποιαδήποτε άκρη της οθόνης".to_string(),
                        geom.grip_rect.center(),
                    ));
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
                // Render Application Icons with macOS Hover Magnification
                // ============================================================
                let horizontal = self.config.edge.is_horizontal();
                let icon_size = self.config.icon_size;
                let step = icon_size + geom.icon_gap;
                let max_mag = self.config.magnification;
                let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
                let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);

                let app_ids: Vec<u64> = self.config.apps.iter().map(|a| a.id).collect();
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
                        hovered_tooltip = Some(("Προσθήκη εφαρμογής".to_string(), empty_rect.center()));
                    }
                } else {
                    // First pass: compute base rects & smooth scales
                    let apps_snapshot: Vec<AppEntry> = self.config.apps.clone();
                    let influence_radius = step * 1.85;

                    for (idx, app) in apps_snapshot.iter().enumerate() {
                        let base_min = if horizontal {
                            Pos2::new(geom.apps_origin.x + idx as f32 * step, geom.apps_origin.y)
                        } else {
                            Pos2::new(geom.apps_origin.x, geom.apps_origin.y + idx as f32 * step)
                        };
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
                                // Finish the current bounce cycle smoothly back down to 0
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
                                // Parabolic gravity hop (75% air time, 25% crisp landing pause)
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

                        // Interactive hit region covers base + lifted icon
                        let hit_rect = base_rect.union(draw_rect);
                        let resp = ui.interact(
                            hit_rect,
                            egui::Id::new(("dock_app_icon", app.id)),
                            Sense::click(),
                        );

                        if resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            if self.config.show_labels_on_hover {
                                hovered_tooltip = Some((app.name.clone(), draw_center));
                            }
                        }

                        // Draw the extracted native Windows icon cleanly without borders/boxes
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

                        // Left click -> launch app
                        if resp.clicked() {
                            app_to_launch = Some((app.id, app.name.clone(), app.path.clone()));
                        }

                        // Right click -> native Windows Explorer context menu (Windows)
                        // or native-style desktop action menu (Linux)
                        #[cfg(windows)]
                        if resp.secondary_clicked() {
                            app_for_context_menu = Some(app.path.clone());
                        }
                        #[cfg(not(windows))]
                        resp.context_menu(|ui| {
                            if ui.button("Άνοιγμα").clicked() {
                                app_to_launch = Some((app.id, app.name.clone(), app.path.clone()));
                                ui.close_menu();
                            }
                            if ui.button("Άνοιγμα φακέλου").clicked() {
                                win_shell::open_containing_folder(&app.path);
                                ui.close_menu();
                            }
                            if ui.button("Αντιγραφή διαδρομής").clicked() {
                                ui.ctx().copy_text(app.path.clone());
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("Επεξεργασία...").clicked() {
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
                // Render Utility & Window Control Buttons
                // (Settings, Pin, Minimize, Close)
                // ============================================================
                #[derive(Clone, Copy)]
                enum CtrlAction {
                    Settings,
                    Pin,
                    Minimize,
                    Close,
                }

                let actions = [
                    CtrlAction::Settings,
                    CtrlAction::Pin,
                    CtrlAction::Minimize,
                    CtrlAction::Close,
                ];

                let bsize = geom.control_btn_size;
                let bgap = geom.control_gap;

                for (i, action) in actions.into_iter().enumerate() {
                    let (col_i, row_i) = if geom.controls_two_tier {
                        (i % 2, i / 2)
                    } else if horizontal {
                        (i, 0)
                    } else {
                        (0, i)
                    };

                    let bmin = Pos2::new(
                        geom.controls_origin.x + col_i as f32 * (bsize + bgap),
                        geom.controls_origin.y + row_i as f32 * (bsize + bgap),
                    );
                    let brect = Rect::from_min_size(bmin, Vec2::splat(bsize));
                    let resp = ui.interact(
                        brect,
                        egui::Id::new(("dock_ctrl_btn", i)),
                        Sense::click(),
                    );

                    let is_pinned_btn = matches!(action, CtrlAction::Pin) && self.config.always_on_top;
                    let is_close_btn = matches!(action, CtrlAction::Close);
                    let is_min_btn = matches!(action, CtrlAction::Minimize);

                    let bg_col = if is_close_btn && resp.hovered() {
                        Color32::from_rgb(239, 68, 68)
                    } else if is_min_btn && resp.hovered() {
                        Color32::from_rgb(245, 158, 11)
                    } else if is_pinned_btn {
                        if resp.hovered() {
                            accent
                        } else {
                            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 210)
                        }
                    } else if resp.hovered() {
                        control_hover_col
                    } else {
                        Color32::TRANSPARENT
                    };

                    if bg_col != Color32::TRANSPARENT {
                        painter.rect_filled(brect, CornerRadius::same(7), bg_col);
                    }

                    let icon_col = if (is_close_btn && resp.hovered())
                        || (is_min_btn && resp.hovered())
                        || is_pinned_btn
                    {
                        Color32::WHITE
                    } else {
                        control_icon_col
                    };

                    match action {
                        CtrlAction::Settings => icons::paint_settings_icon(painter, brect, icon_col),
                        CtrlAction::Pin => {
                            icons::paint_pin_icon(painter, brect, self.config.always_on_top, icon_col)
                        }
                        CtrlAction::Minimize => icons::paint_minimize_icon(painter, brect, icon_col),
                        CtrlAction::Close => icons::paint_close_icon(painter, brect, icon_col),
                    }

                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        let tip = match action {
                            CtrlAction::Settings => "Ρυθμίσεις & Εικονίδια",
                            CtrlAction::Pin => {
                                if self.config.always_on_top {
                                    "Ξεκαρφίτσωμα από πάνω"
                                } else {
                                    "Καρφίτσωμα πάνω από τις εφαρμογές"
                                }
                            }
                            CtrlAction::Minimize => "Ελαχιστοποίηση",
                            CtrlAction::Close => "Κλείσιμο",
                        };
                        hovered_tooltip = Some((tip.to_string(), brect.center()));
                    }

                    if resp.clicked() {
                        match action {
                            CtrlAction::Settings => {
                                self.manager_open = true;
                            }
                            CtrlAction::Pin => {
                                self.config.always_on_top = !self.config.always_on_top;
                                self.save_config();
                            }
                            CtrlAction::Minimize => {
                                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                            }
                            CtrlAction::Close => {
                                self.save_config();
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                    }
                }

                if !self.dragging {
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
                                (pill_rect.top() - geom.mag_extra * 0.65 - tip_size.y * 0.5 - 6.0)
                                    .max(tip_size.y * 0.5 + 2.0)
                            }
                            DockEdge::Top => {
                                (pill_rect.bottom() + geom.mag_extra * 0.65 + tip_size.y * 0.5 + 6.0)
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

        if animating {
            ctx.request_repaint();
        }
    }

    fn render_manager_viewport(&mut self, ctx: &egui::Context) {
        if !self.manager_open {
            return;
        }

        let viewport_id = ViewportId::from_hash_of("my_ribbon_manager_window");
        let builder = ViewportBuilder::default()
            .with_title("myRibbon — Επεξεργασία Εικονιδίων & Ρυθμίσεις")
            .with_inner_size([600.0, 560.0])
            .with_min_inner_size([480.0, 420.0])
            .with_decorations(true)
            .with_transparent(false)
            .with_icon(icons::generate_window_icon());

        let mut close_requested = false;

        ctx.show_viewport_immediate(viewport_id, builder, |child_ctx, _class| {
            // Sync visuals with active Dark / Light mode
            let visuals = match self.config.theme_mode {
                ThemeMode::Dark => egui::Visuals::dark(),
                ThemeMode::Light => egui::Visuals::light(),
            };
            child_ctx.set_visuals(visuals);

            if child_ctx.input(|i| i.viewport().close_requested()) {
                close_requested = true;
            }

            // Allow dragging & dropping files onto the manager window too!
            let dropped = child_ctx.input(|i| i.raw.dropped_files.clone());
            if !dropped.is_empty() {
                for file in dropped {
                    if let Some(path) = file.path {
                        let path_str = path.to_string_lossy().to_string();
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "Εφαρμογή".to_string());
                        self.config.add_app(name, path_str, None);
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
                        ui.selectable_value(
                            &mut self.manager_tab,
                            ManagerTab::Icons,
                            "Εικονίδια & Εφαρμογές",
                        );
                        ui.selectable_value(
                            &mut self.manager_tab,
                            ManagerTab::Appearance,
                            "Εμφάνιση, Χρώματα & Θέση",
                        );
                    });
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::NONE
                        .fill(child_ctx.style().visuals.window_fill)
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(child_ctx, |ui| match self.manager_tab {
                    ManagerTab::Icons => self.render_icons_tab(ui, child_ctx),
                    ManagerTab::Appearance => self.render_appearance_tab(ui),
                });
        });

        if close_requested {
            self.manager_open = false;
            self.editor_draft = None;
        }
    }

    fn render_icons_tab(&mut self, ui: &mut egui::Ui, child_ctx: &egui::Context) {
        let mut changed = false;

        ui.horizontal(|ui| {
            if ui.button("+ Προσθήκη εφαρμογής...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Επιλογή εφαρμογής ή συντόμευσης")
                    .add_filter(
                        "Εφαρμογές & Συντομεύσεις",
                        &["lnk", "exe", "bat", "cmd", "url", "msi", "desktop", "AppImage", "sh"],
                    )
                    .add_filter("Όλα τα αρχεία", &["*"])
                    .pick_file()
                {
                    let name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "Νέα εφαρμογή".to_string());
                    self.editor_draft = Some(AppEditorDraft {
                        editing_id: None,
                        name,
                        path: path.to_string_lossy().to_string(),
                        custom_icon_path: String::new(),
                    });
                }
            }

            if ui.button("Χειροκίνητη προσθήκη").clicked() {
                self.editor_draft = Some(AppEditorDraft::default());
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Επαναφορά αρχικών")
                    .on_hover_text("Επαναφέρει τις 7 αρχικές εφαρμογές δοκιμής")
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
        ui.label(
            egui::RichText::new(
                "Συμβουλή: Μπορείτε επίσης να σύρετε (Drag & Drop) συντομεύσεις ή αρχεία κατευθείαν πάνω στο Ribbon. Δεξί κλικ σε κάθε εικονίδιο στο Ribbon ανοίγει το μενού των Windows.",
            )
            .small()
            .weak(),
        );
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
                        "Επεξεργασία εφαρμογής"
                    } else {
                        "Νέα εφαρμογή"
                    };
                    ui.strong(title);
                    ui.add_space(6.0);

                    egui::Grid::new("app_editor_grid")
                        .num_columns(2)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Όνομα:");
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.name)
                                    .desired_width(360.0)
                                    .hint_text("π.χ. myWhiteboard"),
                            );
                            ui.end_row();

                            ui.label("Διαδρομή:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.path)
                                        .desired_width(290.0)
                                        .hint_text(r"C:\...\app.exe ή .lnk"),
                                );
                                if ui.button("Αναζήτηση...").clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .set_title("Επιλογή αρχείου εφαρμογής")
                                        .add_filter(
                                            "Εφαρμογές & Συντομεύσεις",
                                            &["lnk", "exe", "bat", "cmd", "url", "desktop", "AppImage", "sh"],
                                        )
                                        .add_filter("Όλα τα αρχεία", &["*"])
                                        .pick_file()
                                    {
                                        if draft.name.trim().is_empty() {
                                            if let Some(stem) = p.file_stem() {
                                                draft.name = stem.to_string_lossy().to_string();
                                            }
                                        }
                                        draft.path = p.to_string_lossy().to_string();
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label("Προσαρμοσμένο εικονίδιο:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.custom_icon_path)
                                        .desired_width(235.0)
                                        .hint_text("(Προαιρετικό — αυτόματο από Windows)"),
                                );
                                if ui.button("Επιλογή...").clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .set_title("Επιλογή εικονιδίου")
                                        .add_filter(
                                            "Εικονίδια & Εικόνες",
                                            &["png", "ico", "svg", "jpg", "jpeg", "webp", "bmp", "exe"],
                                        )
                                        .pick_file()
                                    {
                                        draft.custom_icon_path = p.to_string_lossy().to_string();
                                    }
                                }
                                if !draft.custom_icon_path.is_empty()
                                    && ui.button("Αυτόματο").clicked()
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
                            .add_enabled(valid, egui::Button::new("Αποθήκευση"))
                            .clicked()
                        {
                            commit_draft = true;
                        }
                        if ui.button("Ακύρωση").clicked() {
                            close_draft = true;
                        }
                    });
                });

            if commit_draft {
                let final_name = if draft.name.trim().is_empty() {
                    Path::new(draft.path.trim())
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "Εφαρμογή".to_string())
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
                        ui.label("Δεν υπάρχουν ακόμη εφαρμογές στο Ribbon.");
                    });
                }

                for (idx, app) in self.config.apps.iter().enumerate() {
                    egui::Frame::group(ui.style())
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .corner_radius(CornerRadius::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let tex = self.icon_cache.get_or_load(child_ctx, app);
                                ui.image((tex.id(), Vec2::splat(34.0)));
                                ui.add_space(6.0);

                                ui.vertical(|ui| {
                                    ui.strong(&app.name);
                                    let exists = Path::new(&app.path).exists();
                                    let path_text = egui::RichText::new(&app.path).small();
                                    if exists {
                                        ui.label(path_text.weak());
                                    } else {
                                        ui.label(path_text.color(Color32::from_rgb(239, 68, 68)));
                                    }
                                });

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .button("Διαγραφή")
                                            .on_hover_text("Αφαίρεση από το Ribbon")
                                            .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                        if ui.button("Επεξεργασία").clicked() {
                                            edit_entry = Some(app.clone());
                                        }
                                        if ui
                                            .add_enabled(idx + 1 < total, egui::Button::new("▼"))
                                            .on_hover_text("Μετακίνηση κάτω / δεξιά")
                                            .clicked()
                                        {
                                            move_down = Some(idx);
                                        }
                                        if ui
                                            .add_enabled(idx > 0, egui::Button::new("▲"))
                                            .on_hover_text("Μετακίνηση επάνω / αριστερά")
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

    fn render_appearance_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Screen Edge & Pinning
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius::same(10))
                    .show(ui, |ui| {
                        ui.strong("Θέση στην οθόνη");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            for edge in [
                                DockEdge::Bottom,
                                DockEdge::Top,
                                DockEdge::Left,
                                DockEdge::Right,
                            ] {
                                if ui
                                    .selectable_label(self.config.edge == edge, edge.label_gr())
                                    .clicked()
                                {
                                    self.config.edge = edge;
                                    changed = true;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "Μπορείτε επίσης να σύρετε το Ribbon με το ποντίκι σε οποιαδήποτε άκρη της οθόνης.",
                            )
                            .small()
                            .weak(),
                        );
                        ui.add_space(6.0);
                        if ui
                            .checkbox(
                                &mut self.config.always_on_top,
                                "Καρφίτσωμα πάντα πάνω από τις εφαρμογές",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut self.config.show_labels_on_hover,
                                "Εμφάνιση ονόματος εφαρμογής στο πέρασμα του ποντικιού",
                            )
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
                        ui.strong("Μέγεθος Εικονιδίων & Σχήμα");
                        ui.add_space(6.0);

                        egui::Grid::new("size_grid")
                            .num_columns(2)
                            .spacing([12.0, 8.0])
                            .show(ui, |ui| {
                                ui.label("Μέγεθος εικονιδίων:");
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

                                ui.label("Μεγέθυνση hover (iMac):");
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

                                ui.label("Στρογγυλεμένες άκρες:");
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

                                ui.label("Απόσταση από την άκρη:");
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
                        ui.label(
                            egui::RichText::new(
                                "Συμβουλή: Κρατήστε Ctrl + ροδέλα ποντικιού πάνω στο Ribbon για άμεση αυξομείωση μεγέθους.",
                            )
                            .small()
                            .weak(),
                        );
                    });

                ui.add_space(10.0);

                // 3. Dark / Light Mode & Custom Colors
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius::same(10))
                    .show(ui, |ui| {
                        ui.strong("Θέμα & Παραμετροποίηση Χρωμάτων");
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label("Λειτουργία:");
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
                        ui.label(egui::RichText::new("Έτοιμα προφίλ χρωμάτων:").small().weak());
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
                            ThemeMode::Dark => "Χρώματα για Dark Mode:",
                            ThemeMode::Light => "Χρώματα για Light Mode:",
                        };
                        ui.label(mode_label);
                        ui.add_space(4.0);

                        let pal = self.config.active_palette_mut();
                        egui::Grid::new("palette_grid")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                ui.label("Αδιαφάνεια φόντου:");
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

                                if color_row(ui, "Χρώμα φόντου Ribbon:", &mut pal.dock_bg) {
                                    changed = true;
                                }
                                if color_row(ui, "Χρώμα έμφασης (Accent):", &mut pal.accent) {
                                    changed = true;
                                }
                                if color_row(ui, "Εικονίδια ελέγχου:", &mut pal.control_icon) {
                                    changed = true;
                                }
                                if color_row(ui, "Φόντο ετικέτας (Tooltip):", &mut pal.tooltip_bg) {
                                    changed = true;
                                }
                                if color_row(ui, "Κείμενο ετικέτας:", &mut pal.tooltip_text) {
                                    changed = true;
                                }
                            });

                        ui.add_space(8.0);
                        if ui.button("Επαναφορά προεπιλεγμένων χρωμάτων").clicked() {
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

fn compute_dock_geometry(config: &AppConfig) -> DockGeometry {
    let horizontal = config.edge.is_horizontal();
    let icon_size = config.icon_size.clamp(28.0, 96.0);
    let icon_gap = (icon_size * 0.20).clamp(6.0, 16.0);
    let pill_pad = (icon_size * 0.22).clamp(8.0, 16.0);
    let mag_extra = (icon_size * (config.magnification - 1.0)).ceil().max(4.0);
    let bounce_headroom = (icon_size * 0.42).clamp(14.0, 24.0);
    let anim_headroom = (mag_extra + bounce_headroom * 0.75).max(bounce_headroom + 6.0);

    let app_count = config.apps.len().max(1);
    let apps_span = app_count as f32 * icon_size + (app_count.saturating_sub(1)) as f32 * icon_gap;

    // Responsive control cluster: compact 2x2 grid when icon_size >= 40, else 1x4 strip
    let controls_two_tier = icon_size >= 40.0;
    let control_gap = 4.0f32;
    let control_btn_size = if controls_two_tier {
        ((icon_size - control_gap) * 0.5).clamp(20.0, 30.0)
    } else {
        24.0f32
    };

    let (controls_main_span, controls_cross_span) = if controls_two_tier {
        let side = 2.0 * control_btn_size + control_gap;
        (side, side)
    } else {
        (4.0 * control_btn_size + 3.0 * control_gap, control_btn_size)
    };

    let grip_main = 16.0f32;
    let grip_gap = 8.0f32;
    let divider_pad = 10.0f32;

    let pill_main = pill_pad
        + grip_main
        + grip_gap
        + apps_span
        + divider_pad * 2.0
        + 1.5
        + controls_main_span
        + pill_pad;

    let pill_cross = icon_size.max(controls_cross_span) + pill_pad * 2.0;

    let shadow_margin = 8.0f32;

    if horizontal {
        let inward_headroom = anim_headroom + 34.0;
        let side_margin = 28.0f32;

        let win_w = pill_main + side_margin * 2.0;
        let win_h = pill_cross + inward_headroom + shadow_margin;

        let pill_top = match config.edge {
            DockEdge::Bottom => inward_headroom,
            DockEdge::Top => shadow_margin,
            _ => unreachable!(),
        };
        let pill_rect = Rect::from_min_size(
            Pos2::new(side_margin, pill_top),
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

        let ctrl_x = div_x + 1.5 + divider_pad;
        let ctrl_y = pill_rect.center().y - controls_cross_span * 0.5;

        DockGeometry {
            window_size: Vec2::new(win_w.ceil(), win_h.ceil()),
            pill_rect,
            grip_rect,
            apps_origin,
            divider_a,
            divider_b,
            controls_origin: Pos2::new(ctrl_x, ctrl_y),
            control_btn_size,
            control_gap,
            controls_two_tier,
            icon_gap,
            mag_extra,
        }
    } else {
        // Vertical dock (Left or Right)
        let inward_headroom = anim_headroom + 10.0;
        let top_tooltip_margin = 44.0f32; // Space above pill for wrapped hover tooltip
        let bottom_margin = shadow_margin;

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

        let ctrl_x = pill_rect.center().x - controls_cross_span * 0.5;
        let ctrl_y = div_y + 1.5 + divider_pad;

        DockGeometry {
            window_size: Vec2::new(win_w.ceil(), win_h.ceil()),
            pill_rect,
            grip_rect,
            apps_origin,
            divider_a,
            divider_b,
            controls_origin: Pos2::new(ctrl_x, ctrl_y),
            control_btn_size,
            control_gap,
            controls_two_tier,
            icon_gap,
            mag_extra,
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
