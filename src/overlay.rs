use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    auto_accept: Arc<AtomicBool>,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    quit_hotkey_id: Option<u32>,
    toggle_hotkey_id: Option<u32>,
    auto_accept_hotkey_id: Option<u32>,
}

impl OverlayApp {
    fn new(
        receiver: Receiver<OverlayUpdate>,
        context: &egui::Context,
        auto_accept: Arc<AtomicBool>,
    ) -> Self {
        install_cjk_font(context);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::TRANSPARENT;
        visuals.window_fill = egui::Color32::TRANSPARENT;
        context.set_visuals(visuals);

        let mut hotkey_manager = None;
        let mut quit_hotkey_id = None;
        let mut toggle_hotkey_id = None;
        let mut auto_accept_hotkey_id = None;
        match GlobalHotKeyManager::new() {
            Ok(manager) => {
                let quit = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyQ);
                let toggle = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyH);
                let auto_accept_hotkey =
                    HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyA);
                let quit_id = quit.id();
                let toggle_id = toggle.id();
                let auto_accept_id = auto_accept_hotkey.id();
                let quit_ok = manager.register(quit).is_ok();
                let toggle_ok = manager.register(toggle).is_ok();
                let auto_accept_ok = manager.register(auto_accept_hotkey).is_ok();
                if quit_ok {
                    quit_hotkey_id = Some(quit_id);
                }
                if toggle_ok {
                    toggle_hotkey_id = Some(toggle_id);
                }
                if auto_accept_ok {
                    auto_accept_hotkey_id = Some(auto_accept_id);
                }
                if !quit_ok || !toggle_ok || !auto_accept_ok {
                    crate::logging::write(
                        "warning: could not register Ctrl+Alt+Q / Ctrl+Alt+H / Ctrl+Alt+A global hotkeys",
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
            auto_accept,
            _hotkey_manager: hotkey_manager,
            quit_hotkey_id,
            toggle_hotkey_id,
            auto_accept_hotkey_id,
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
            if Some(event.id) == self.auto_accept_hotkey_id {
                let enabled = !self.auto_accept.load(Ordering::Relaxed);
                self.auto_accept.store(enabled, Ordering::Relaxed);
                crate::logging::write(&format!(
                    "[auto-accept] {} (Ctrl+Alt+A)",
                    if enabled { "enabled" } else { "disabled" }
                ));
                if let Err(error) = crate::settings::set_auto_accept(enabled) {
                    crate::logging::write(&format!(
                        "[auto-accept] failed to save settings: {error:#}"
                    ));
                }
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
            let rect = egui::Rect::from_min_size(
                egui::pos2(left, LABEL_TOP),
                egui::vec2(label_width, height),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                draw_slot(ui, slot, Some(index) == recommended_index);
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

mod hextech {
    use eframe::egui::Color32;

    pub const GOLD: Color32 = Color32::from_rgb(200, 155, 60);
    pub const GOLD_BRIGHT: Color32 = Color32::from_rgb(240, 230, 210);
    pub const GOLD_GLOW: Color32 = Color32::from_rgb(255, 214, 120);
    pub const NAVY: Color32 = Color32::from_rgba_premultiplied(1, 10, 19, 246);
    pub const NAVY_BEST: Color32 = Color32::from_rgba_premultiplied(30, 24, 10, 248);
    pub const TEAL_SHEEN: Color32 = Color32::from_rgba_premultiplied(6, 28, 36, 120);
    pub const TEXT_NAME: Color32 = Color32::from_rgb(240, 230, 210);
    pub const TEXT_LABEL: Color32 = Color32::from_rgb(130, 140, 140);
    pub const TEXT_VALUE: Color32 = Color32::from_rgb(205, 250, 250);
    pub const BAR_TRACK: Color32 = Color32::from_rgba_premultiplied(30, 35, 40, 200);
}

const SLOT_HEIGHT: f32 = 66.0;
const SLOT_CHAMFER: f32 = 9.0;
/// Gap above each card inside the overlay strip. Small values push the cards
/// towards the top of the screen, away from the in-game augment cards below.
const LABEL_TOP: f32 = 32.0;

fn chamfered(rect: egui::Rect, chamfer: f32) -> Vec<egui::Pos2> {
    let c = chamfer.min(rect.height() / 2.0).min(rect.width() / 2.0);
    let (l, t, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    vec![
        egui::pos2(l + c, t),
        egui::pos2(r - c, t),
        egui::pos2(r, t + c),
        egui::pos2(r, b - c),
        egui::pos2(r - c, b),
        egui::pos2(l + c, b),
        egui::pos2(l, b - c),
        egui::pos2(l, t + c),
    ]
}

fn diamond(center: egui::Pos2, radius: f32) -> Vec<egui::Pos2> {
    vec![
        center + egui::vec2(0.0, -radius),
        center + egui::vec2(radius, 0.0),
        center + egui::vec2(0.0, radius),
        center + egui::vec2(-radius, 0.0),
    ]
}

fn draw_slot(ui: &mut egui::Ui, slot: &SlotView, best: bool) {
    // Strokes and the recommended glow sit on/outside the card edge; widen the
    // clip so they are not cut off.
    ui.set_clip_rect(ui.clip_rect().expand(6.0));
    let outer = ui.max_rect();
    let rect = egui::Rect::from_min_size(
        outer.min,
        egui::vec2(outer.width(), SLOT_HEIGHT.min(outer.height())),
    );
    let painter = ui.painter();
    let rarity = rarity_color(slot.rarity);
    let frame_color = if best {
        hextech::GOLD_GLOW
    } else {
        hextech::GOLD
    };

    if best {
        for (spread, alpha) in [(4.5, 28u8), (3.0, 50), (1.5, 90)] {
            let glow = egui::Color32::from_rgba_unmultiplied(255, 200, 90, alpha);
            painter.add(egui::Shape::closed_line(
                chamfered(rect.expand(spread), SLOT_CHAMFER + spread * 0.4),
                egui::Stroke::new(1.5, glow),
            ));
        }
    }

    let fill = if best {
        hextech::NAVY_BEST
    } else {
        hextech::NAVY
    };
    painter.add(egui::Shape::convex_polygon(
        chamfered(rect, SLOT_CHAMFER),
        fill,
        egui::Stroke::new(if best { 2.0 } else { 1.4 }, frame_color),
    ));
    let sheen = egui::Rect::from_min_max(
        rect.min + egui::vec2(2.0, 2.0),
        egui::pos2(rect.right() - 2.0, rect.center().y),
    );
    painter.add(egui::Shape::convex_polygon(
        chamfered(sheen, SLOT_CHAMFER - 2.0),
        hextech::TEAL_SHEEN,
        egui::Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(
        chamfered(rect.shrink(3.5), SLOT_CHAMFER - 3.0),
        egui::Stroke::new(
            0.8,
            egui::Color32::from_rgba_unmultiplied(200, 155, 60, if best { 110 } else { 55 }),
        ),
    ));

    let ornament = egui::pos2(rect.center().x, rect.top());
    painter.add(egui::Shape::convex_polygon(
        diamond(ornament, 4.5),
        hextech::NAVY,
        egui::Stroke::new(1.2, frame_color),
    ));
    painter.add(egui::Shape::convex_polygon(
        diamond(ornament, 1.8),
        frame_color,
        egui::Stroke::NONE,
    ));

    let content_left = rect.left() + 30.0;
    let content_right = rect.right() - 14.0;
    let name_center_y = rect.top() + 21.0;

    let gem = egui::pos2(rect.left() + 16.0, name_center_y);
    painter.add(egui::Shape::convex_polygon(
        diamond(gem, 7.0),
        egui::Color32::from_rgba_unmultiplied(rarity.r(), rarity.g(), rarity.b(), 60),
        egui::Stroke::new(1.2, rarity),
    ));
    painter.add(egui::Shape::convex_polygon(
        diamond(gem, 3.0),
        rarity,
        egui::Stroke::NONE,
    ));

    let tier_width = if let Some(tier) = slot.tier {
        let color = tier_color(tier);
        let badge = egui::Rect::from_center_size(
            egui::pos2(content_right - 13.0, name_center_y),
            egui::vec2(26.0, 18.0),
        );
        painter.add(egui::Shape::convex_polygon(
            chamfered(badge, 5.0),
            egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 40),
            egui::Stroke::new(1.0, color),
        ));
        painter.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            format!("T{tier}"),
            egui::FontId::proportional(11.5),
            color,
        );
        badge.width() + 8.0
    } else {
        0.0
    };

    let name_rect = painter.text(
        egui::pos2(content_left, name_center_y),
        egui::Align2::LEFT_CENTER,
        &slot.name,
        egui::FontId::proportional(18.0),
        if best {
            hextech::GOLD_BRIGHT
        } else {
            hextech::TEXT_NAME
        },
    );

    let badge = match slot.recommend_score {
        Some(score) => {
            let (label, fill, text) = recommend_style(score);
            Some((
                format!("{label} {:.0}", (score * 100.0).round()),
                fill,
                text,
            ))
        }
        None if best => Some((
            "推荐".to_string(),
            hextech::GOLD_GLOW,
            egui::Color32::from_rgb(40, 30, 10),
        )),
        None => None,
    };
    if let Some((text, fill, text_color)) = badge {
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(10.5), text_color);
        let size = galley.size() + egui::vec2(12.0, 4.0);
        let left = name_rect.right() + 8.0;
        if left + size.x <= content_right - tier_width {
            let badge_rect =
                egui::Rect::from_min_size(egui::pos2(left, name_center_y - size.y / 2.0), size);
            painter.add(egui::Shape::convex_polygon(
                chamfered(badge_rect, 4.0),
                fill,
                egui::Stroke::NONE,
            ));
            painter.galley(
                badge_rect.center() - galley.size() / 2.0,
                galley,
                text_color,
            );
        }
    }

    let stats_y = rect.top() + 44.0;
    let mut cursor = content_left;
    let value_color = if best {
        hextech::GOLD_GLOW
    } else {
        hextech::TEXT_VALUE
    };
    for (label, value) in [("胜率", slot.win_rate), ("选取", slot.pick_rate)] {
        let label_rect = painter.text(
            egui::pos2(cursor, stats_y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.0),
            hextech::TEXT_LABEL,
        );
        let value_text = value
            .map(|rate| format!("{:.1}%", rate * 100.0))
            .unwrap_or_else(|| "—".to_string());
        let value_rect = painter.text(
            egui::pos2(label_rect.right() + 5.0, stats_y),
            egui::Align2::LEFT_CENTER,
            value_text,
            egui::FontId::proportional(13.5),
            value_color,
        );
        cursor = value_rect.right() + 16.0;
    }

    if let Some(score) = slot.recommend_score {
        let track = egui::Rect::from_min_max(
            egui::pos2(content_left, rect.bottom() - 10.0),
            egui::pos2(content_right, rect.bottom() - 8.0),
        );
        painter.rect_filled(track, 1.0, hextech::BAR_TRACK);
        let filled = egui::Rect::from_min_size(
            track.min,
            egui::vec2(track.width() * score.clamp(0.0, 1.0), track.height()),
        );
        painter.rect_filled(filled, 1.0, score_color(score));
        painter.add(egui::Shape::convex_polygon(
            diamond(egui::pos2(filled.right(), track.center().y), 3.0),
            score_color(score),
            egui::Stroke::NONE,
        ));
    }
}

fn tier_color(tier: u32) -> egui::Color32 {
    match tier {
        0 | 1 => egui::Color32::from_rgb(255, 140, 90),
        2 => egui::Color32::from_rgb(244, 200, 100),
        3 => egui::Color32::from_rgb(120, 210, 170),
        4 => egui::Color32::from_rgb(110, 170, 230),
        _ => egui::Color32::from_rgb(140, 150, 160),
    }
}

fn recommend_style(score: f32) -> (&'static str, egui::Color32, egui::Color32) {
    let dark = egui::Color32::from_rgb(38, 28, 10);
    let label = crate::recommend::label_for_score(score as f64);
    let fill = score_color(score);
    (label, fill, dark)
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
    auto_accept: Arc<AtomicBool>,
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
        Box::new(move |cc| {
            Ok(Box::new(OverlayApp::new(
                receiver,
                &cc.egui_ctx,
                auto_accept,
            )))
        }),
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
            // Leave a real margin so the rounded corner and the 2.2px gold
            // stroke can never be clipped by the window region.
            let left = (left_norm * width - 8.0).max(0.0);
            let right = (right_norm * width + 8.0).min(width);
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
