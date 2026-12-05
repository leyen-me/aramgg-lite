use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

#[derive(Debug, Clone)]
pub struct SlotView {
    pub name: String,
    pub win_rate: Option<f64>,
    pub pick_rate: Option<f64>,
    pub tier: Option<u32>,
    pub rarity: u32,
    pub recommend_score: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct OverlayLayout {
    /// Normalized (left, right) edges of each in-game card.
    pub cards: Vec<(f32, f32)>,
}

impl OverlayLayout {
    pub fn from_spans(spans: &[(f32, f32)]) -> Self {
        Self {
            cards: spans.to_vec(),
        }
    }

    pub fn from_ratios(slot_count: usize, card_width_ratio: f64, gap_ratio: f64) -> Self {
        let slot_count = slot_count.max(1);
        let group_width =
            card_width_ratio * slot_count as f64 + gap_ratio * (slot_count as f64 - 1.0);
        let group_left = (1.0 - group_width) / 2.0;
        let cards = (0..slot_count)
            .map(|index| {
                let left = group_left + index as f64 * (card_width_ratio + gap_ratio);
                (left as f32, (left + card_width_ratio) as f32)
            })
            .collect();
        Self { cards }
    }

    pub fn empty() -> Self {
        Self { cards: Vec::new() }
    }
}

#[derive(Debug, Clone)]
pub enum OverlayUpdate {
    Show {
        slots: Vec<SlotView>,
        layout: OverlayLayout,
    },
    Hide,
}

pub struct OverlayApp {
    receiver: Receiver<OverlayUpdate>,
    slots: Vec<SlotView>,
    layout: OverlayLayout,
    visible: bool,
    last_applied_visible: bool,
    visibility_initialized: bool,
    manual_hidden: bool,
    last_region_key: String,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    quit_hotkey_id: Option<u32>,
    toggle_hotkey_id: Option<u32>,
}

impl OverlayApp {
    fn new(receiver: Receiver<OverlayUpdate>, context: &egui::Context) -> Self {
        install_cjk_font(context);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::TRANSPARENT;
        visuals.window_fill = egui::Color32::TRANSPARENT;
        context.set_visuals(visuals);

        let mut hotkey_manager = None;
        let mut quit_hotkey_id = None;
        let mut toggle_hotkey_id = None;
        match GlobalHotKeyManager::new() {
            Ok(manager) => {
                let quit = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyQ);
                let toggle = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyH);
                let quit_id = quit.id();
                let toggle_id = toggle.id();
                let quit_ok = manager.register(quit).is_ok();
                let toggle_ok = manager.register(toggle).is_ok();
                if quit_ok {
                    quit_hotkey_id = Some(quit_id);
                }
                if toggle_ok {
                    toggle_hotkey_id = Some(toggle_id);
                }
                if !quit_ok || !toggle_ok {
                    crate::logging::write(
                        "warning: could not register Ctrl+Alt+Q / Ctrl+Alt+H global hotkeys",
                    );
                }
                hotkey_manager = Some(manager);
            }
            Err(error) => {
                crate::logging::write(&format!("warning: global hotkeys unavailable: {error}"));
            }
        }

        // eframe can still present the window on the first frame even when
        // `with_visible(false)` is set, so hide it explicitly before any paint.
        context.send_viewport_cmd(egui::ViewportCommand::Visible(false));

        Self {
            receiver,
            slots: Vec::new(),
            layout: OverlayLayout::empty(),
            visible: false,
            last_applied_visible: false,
            visibility_initialized: false,
            manual_hidden: false,
            last_region_key: String::new(),
            _hotkey_manager: hotkey_manager,
            quit_hotkey_id,
            toggle_hotkey_id,
        }
    }
}

impl eframe::App for OverlayApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Keep this callback alive while the window is hidden so hotkeys and the
        // worker channel are still polled.
        if !self.last_applied_visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }

        let hotkey_receiver = GlobalHotKeyEvent::receiver();
        while let Ok(event) = hotkey_receiver.try_recv() {
            if event.state != HotKeyState::Pressed {
                continue;
            }
            if Some(event.id) == self.quit_hotkey_id {
                std::process::exit(0);
            }
            if Some(event.id) == self.toggle_hotkey_id {
                self.manual_hidden = !self.manual_hidden;
            }
        }

        while let Ok(update) = self.receiver.try_recv() {
            match update {
                OverlayUpdate::Show { slots, layout } => {
                    self.slots = slots;
                    self.layout = layout;
                    self.visible = true;
                }
                OverlayUpdate::Hide => {
                    self.visible = false;
                }
            }
        }

        let want_visible = self.visible && !self.manual_hidden;
        if !self.visibility_initialized || want_visible != self.last_applied_visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(want_visible));
            self.visibility_initialized = true;
            self.last_applied_visible = want_visible;
        }

        if want_visible {
            // winit re-applies window styles when showing the window, so keep
            // the no-activate/tool-window/no-shadow flags enforced while visible.
            apply_no_activate();

            // Clip the full-width window to the label rectangles. Without this,
            // Windows can draw a faint box/shadow across the whole transparent strip.
            // Include the viewport size in the key so a first-frame size change
            // re-applies the region instead of leaving the right edge clipped.
            let viewport = ctx.viewport_rect();
            let region_key = format!(
                "{:.2}x{:.2}:{:?}",
                viewport.width(),
                viewport.height(),
                self.layout.cards
            );
            if region_key != self.last_region_key {
                apply_window_region(ctx, &self.layout);
                self.last_region_key = region_key;
            }
        }

        ctx.request_repaint_after(Duration::from_millis(80));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.visible || self.manual_hidden {
            return;
        }
        let recommended_index = recommended_index(&self.slots);

        let width = ui.available_width();
        if width <= 0.0 || self.layout.cards.is_empty() {
            return;
        }
        let height = (ui.available_height() - 8.0).max(60.0);

        for (index, slot) in self.slots.iter().enumerate() {
            let Some((left_norm, right_norm)) = self.layout.cards.get(index).copied() else {
                continue;
            };
            let left = (left_norm * width).max(0.0);
            let right = (right_norm * width).min(width);
            let label_width = (right - left).max(80.0);
            let left = left.min((width - label_width).max(0.0));
            let rect =
                egui::Rect::from_min_size(egui::pos2(left, 4.0), egui::vec2(label_width, height));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                draw_slot(ui, slot, Some(index) == recommended_index, label_width);
            });
        }
    }
}

fn recommended_index(slots: &[SlotView]) -> Option<usize> {
    let scored = slots
        .iter()
        .enumerate()
        .filter_map(|(index, slot)| slot.recommend_score.map(|score| (index, score)))
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .map(|(index, _)| index)
        .or_else(|| recommended_slot(slots))
}

/// Fallback order when no recommendation score is available: lower tier first,
/// then higher win rate, then higher pick rate.
fn recommended_slot(slots: &[SlotView]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, slot) in slots.iter().enumerate() {
        match best {
            None => best = Some(index),
            Some(best_index) => {
                if slot_is_better(slot, &slots[best_index]) {
                    best = Some(index);
                }
            }
        }
    }
    best
}

fn slot_is_better(candidate: &SlotView, current: &SlotView) -> bool {
    let candidate_tier = candidate.tier.unwrap_or(u32::MAX);
    let current_tier = current.tier.unwrap_or(u32::MAX);
    if candidate_tier != current_tier {
        return candidate_tier < current_tier;
    }

    match (candidate.win_rate, current.win_rate) {
        (Some(candidate_rate), Some(current_rate)) => {
            if (candidate_rate - current_rate).abs() > 0.001 {
                return candidate_rate > current_rate;
            }
        }
        (Some(_), None) => return true,
        (None, Some(_)) => return false,
        (None, None) => {}
    }

    match (candidate.pick_rate, current.pick_rate) {
        (Some(candidate_rate), Some(current_rate)) => candidate_rate > current_rate,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => false,
    }
}

fn draw_slot(ui: &mut egui::Ui, slot: &SlotView, best: bool, label_width: f32) {
    let rarity = rarity_color(slot.rarity);
    // The highest-win-rate option gets a filled gold card, not just a gold
    // number, so it is readable at a glance.
    let (fill, border, border_width, stripe, name_color, stat_color) = if best {
        (
            egui::Color32::from_rgba_unmultiplied(82, 62, 24, 250),
            egui::Color32::from_rgb(244, 204, 108),
            2.2,
            egui::Color32::from_rgb(244, 204, 108),
            egui::Color32::from_rgb(255, 249, 232),
            egui::Color32::from_rgb(255, 220, 142),
        )
    } else {
        (
            egui::Color32::from_rgba_unmultiplied(10, 15, 21, 248),
            rarity,
            1.2,
            rarity,
            egui::Color32::from_rgb(246, 239, 224),
            egui::Color32::from_rgb(196, 206, 216),
        )
    };

    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(border_width, border))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((label_width - 24.0).max(120.0));
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(4.0, 46.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, stripe);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&slot.name)
                                .size(19.0)
                                .strong()
                                .color(name_color),
                        );
                        if let Some(score) = slot.recommend_score {
                            let (label, badge_fill, badge_text) = recommend_style(score);
                            ui.add_space(6.0);
                            egui::Frame::NONE
                                .fill(badge_fill)
                                .corner_radius(4)
                                .inner_margin(egui::Margin::symmetric(5, 1))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{label} {:.0}",
                                            (score * 100.0).round()
                                        ))
                                        .size(10.0)
                                        .strong()
                                        .color(badge_text),
                                    );
                                });
                        } else if best {
                            ui.add_space(6.0);
                            egui::Frame::NONE
                                .fill(egui::Color32::from_rgb(244, 204, 108))
                                .corner_radius(4)
                                .inner_margin(egui::Margin::symmetric(5, 1))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new("推荐")
                                            .size(10.0)
                                            .strong()
                                            .color(egui::Color32::from_rgb(40, 30, 10)),
                                    );
                                });
                        }
                    });
                    let win = slot
                        .win_rate
                        .map(|rate| format!("胜率 {:.1}%", rate * 100.0))
                        .unwrap_or_else(|| "胜率 —".to_string());
                    let pick = slot
                        .pick_rate
                        .map(|rate| format!("选取 {:.1}%", rate * 100.0))
                        .unwrap_or_else(|| "选取 —".to_string());
                    let tier = slot
                        .tier
                        .map(|tier| format!("  T{tier}"))
                        .unwrap_or_default();
                    ui.label(
                        egui::RichText::new(format!("{win}   {pick}{tier}"))
                            .size(12.5)
                            .color(stat_color),
                    );
                    if let Some(score) = slot.recommend_score {
                        let width = ui.available_width().max(1.0);
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(width, 3.0), egui::Sense::hover());
                        ui.painter().rect_filled(
                            rect,
                            1.5,
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                        );
                        let filled = egui::Rect::from_min_size(
                            rect.min,
                            egui::vec2(width * score.clamp(0.0, 1.0), rect.height()),
                        );
                        ui.painter().rect_filled(filled, 1.5, score_color(score));
                    }
                });
            });
        });
}

fn recommend_style(score: f32) -> (&'static str, egui::Color32, egui::Color32) {
    let dark = egui::Color32::from_rgb(38, 28, 10);
    if score >= 0.6 {
        ("必选", egui::Color32::from_rgb(244, 190, 92), dark)
    } else if score >= 0.5 {
        ("强", egui::Color32::from_rgb(222, 198, 120), dark)
    } else if score >= 0.4 {
        ("推荐", egui::Color32::from_rgb(120, 196, 150), dark)
    } else if score >= 0.3 {
        ("可选", egui::Color32::from_rgb(126, 160, 196), dark)
    } else {
        ("冷门", egui::Color32::from_rgb(130, 142, 154), dark)
    }
}

fn score_color(score: f32) -> egui::Color32 {
    if score >= 0.6 {
        egui::Color32::from_rgb(244, 190, 92)
    } else if score >= 0.5 {
        egui::Color32::from_rgb(222, 198, 120)
    } else if score >= 0.4 {
        egui::Color32::from_rgb(120, 196, 150)
    } else if score >= 0.3 {
        egui::Color32::from_rgb(126, 160, 196)
    } else {
        egui::Color32::from_rgb(130, 142, 154)
    }
}

fn rarity_color(rarity: u32) -> egui::Color32 {
    match rarity {
        0 => egui::Color32::from_rgb(176, 188, 198),
        1 => egui::Color32::from_rgb(212, 169, 78),
        2 => egui::Color32::from_rgb(160, 132, 255),
        _ => egui::Color32::from_rgb(120, 200, 160),
    }
}

fn install_cjk_font(context: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ];
    for path in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "cjk".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "cjk".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("cjk".to_owned());
        context.set_fonts(fonts);
        return;
    }
}

pub fn run(
    receiver: Receiver<OverlayUpdate>,
    position: [f32; 2],
    size: [f32; 2],
) -> eframe::Result {
    #[cfg(windows)]
    std::thread::spawn(|| {
        // Apply WS_EX_NOACTIVATE as soon as the window exists so showing the
        // overlay never pulls focus away from the game.
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            if apply_no_activate() {
                return;
            }
        }
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_position(position)
            .with_decorations(false)
            .with_transparent(true)
            .with_has_shadow(false)
            .with_always_on_top()
            .with_mouse_passthrough(true)
            .with_resizable(false)
            .with_active(false)
            .with_taskbar(false)
            .with_visible(false),
        ..Default::default()
    };

    eframe::run_native(
        "ARAMGG Lite",
        options,
        Box::new(move |cc| Ok(Box::new(OverlayApp::new(receiver, &cc.egui_ctx)))),
    )
}

#[cfg(windows)]
fn apply_window_region(ctx: &egui::Context, layout: &OverlayLayout) {
    use windows_sys::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetWindowRgn,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;

    if layout.cards.is_empty() {
        return;
    }
    let screen = ctx.viewport_rect();
    let width = screen.width();
    if width <= 0.0 {
        return;
    }
    let scale = ctx.pixels_per_point();
    let height = screen.height().max(1.0);

    let title: Vec<u16> = "ARAMGG Lite\0".encode_utf16().collect();
    unsafe {
        let window = FindWindowW(std::ptr::null(), title.as_ptr());
        if window.is_null() {
            return;
        }
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return;
        }
        for (left_norm, right_norm) in &layout.cards {
            // Two extra pixels keep the 1.2px frame stroke and rounded corners
            // from being clipped by the window region.
            let left = (left_norm * width - 2.0).max(0.0);
            let right = (right_norm * width + 2.0).min(width);
            let rect = CreateRectRgn(
                (left * scale).round() as i32,
                0,
                (right * scale).round() as i32,
                (height * scale).round() as i32,
            );
            if !rect.is_null() {
                CombineRgn(region, region, rect, RGN_OR);
                DeleteObject(rect);
            }
        }
        // SetWindowRgn takes ownership of the region.
        SetWindowRgn(window, region, 1);
    }
}

#[cfg(windows)]
fn apply_no_activate() -> bool {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    let title: Vec<u16> = "ARAMGG Lite\0".encode_utf16().collect();
    unsafe {
        let window = FindWindowW(std::ptr::null(), title.as_ptr());
        if window.is_null() {
            return false;
        }
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let updated = style | (WS_EX_NOACTIVATE as isize) | (WS_EX_TOOLWINDOW as isize);
        if updated != style {
            SetWindowLongPtrW(window, GWL_EXSTYLE, updated);
            SetWindowPos(
                window,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        // Windows 11 draws a rounded border and a drop shadow around top-level
        // windows, which shows up as a faint box even when the surface is
        // transparent. Turn both off for the overlay.
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&corner) as u32,
        );
        let border = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_BORDER_COLOR as u32,
            &border as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&border) as u32,
        );
        let nc_policy = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_NCRENDERING_POLICY as u32,
            &nc_policy as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&nc_policy) as u32,
        );
        true
    }
}
