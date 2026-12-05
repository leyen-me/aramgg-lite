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
}

#[derive(Debug, Clone)]
pub enum OverlayUpdate {
    Show(Vec<SlotView>),
    Hide,
}

pub struct OverlayApp {
    receiver: Receiver<OverlayUpdate>,
    slots: Vec<SlotView>,
    visible: bool,
    last_applied_visible: bool,
    manual_hidden: bool,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    quit_hotkey_id: Option<u32>,
    toggle_hotkey_id: Option<u32>,
}

impl OverlayApp {
    fn new(receiver: Receiver<OverlayUpdate>, context: &egui::Context) -> Self {
        install_cjk_font(context);
        context.set_visuals(egui::Visuals::dark());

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

        Self {
            receiver,
            slots: Vec::new(),
            visible: false,
            last_applied_visible: false,
            manual_hidden: false,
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
                OverlayUpdate::Show(slots) => {
                    self.slots = slots;
                    self.visible = true;
                }
                OverlayUpdate::Hide => {
                    self.visible = false;
                }
            }
        }

        let want_visible = self.visible && !self.manual_hidden;
        if want_visible != self.last_applied_visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(want_visible));
            self.last_applied_visible = want_visible;
        }

        ctx.request_repaint_after(Duration::from_millis(80));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.visible || self.manual_hidden {
            return;
        }
        let best_win_rate = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| slot.win_rate.map(|rate| (index, rate)))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(index, _)| index);

        ui.add_space(6.0);
        ui.horizontal_centered(|ui| {
            ui.add_space(8.0);
            for (index, slot) in self.slots.iter().enumerate() {
                draw_slot(ui, slot, Some(index) == best_win_rate);
                ui.add_space(8.0);
            }
        });
    }
}

fn draw_slot(ui: &mut egui::Ui, slot: &SlotView, best: bool) {
    let accent = rarity_color(slot.rarity);
    egui::Frame::NONE
        .fill(egui::Color32::from_rgba_unmultiplied(12, 18, 24, 246))
        .stroke(egui::Stroke::new(1.2, accent))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(196.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(4.0, 46.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, accent);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(&slot.name)
                            .size(19.0)
                            .strong()
                            .color(egui::Color32::from_rgb(244, 236, 220)),
                    );
                    let win = slot
                        .win_rate
                        .map(|rate| {
                            if best {
                                format!("★ 胜率 {:.1}%", rate * 100.0)
                            } else {
                                format!("胜率 {:.1}%", rate * 100.0)
                            }
                        })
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
                            .color(if best {
                                egui::Color32::from_rgb(222, 191, 126)
                            } else {
                                egui::Color32::from_rgb(178, 190, 200)
                            }),
                    );
                });
            });
        });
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
fn apply_no_activate() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE,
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
        }
        true
    }
}
