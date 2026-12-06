use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::analyze::{AnalysisResult, analyze, gate};
use crate::capture::Capture;
use crate::image_raw::RawImage;
use crate::lcu::LcuClient;
use crate::logging;
use crate::ocr::engine::RecEngine;
use crate::overlay::{OverlayLayout, OverlayUpdate, SlotView};

const PHASE_POLL_INTERVAL: Duration = Duration::from_secs(2);
const PROBE_INTERVAL: Duration = Duration::from_millis(100);
const FULL_GATE_FALLBACK: Duration = Duration::from_millis(1000);
const ACTIVE_INTERVAL: Duration = Duration::from_millis(350);
const ACTIVE_HOLD: Duration = Duration::from_secs(10);
const OVERLAY_GRACE: Duration = Duration::from_millis(1500);
const READY_CHECK_PHASE: &str = "ReadyCheck";

struct ChampionContext {
    shard: crate::data::ChampionShard,
}

pub fn spawn(sender: Sender<OverlayUpdate>, resources: PathBuf, auto_accept: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        if let Err(error) = run(sender, resources, auto_accept) {
            logging::write(&format!("worker stopped: {error:#}"));
        }
    });
}

fn run(
    sender: Sender<OverlayUpdate>,
    resources: PathBuf,
    auto_accept: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let data_dir = crate::data::data_dir();
    let mut table = crate::data::load_best(&resources, &data_dir)?;
    logging::write(&format!(
        "[data] loaded {} (patch {}, {} augments)",
        table.data_version.as_deref().unwrap_or("bundled"),
        table.game_patch.as_deref().unwrap_or("?"),
        table.len()
    ));
    let (data_sender, data_receiver) = std::sync::mpsc::channel();
    crate::data::spawn_updater(data_sender, table.data_version.clone(), data_dir.clone());
    let mut engine = RecEngine::new(
        resources.join("ocr").join("rec.onnx"),
        resources.join("ocr").join("rec.yml"),
    )?;
    let _ = engine.warmup();
    let mut capture = Capture::primary().ok();
    if let Some(capture) = &capture
        && let Ok((width, height)) = capture.size()
    {
        let (x, y, w, h) = crate::ocr::probe::probe_rect(width, height);
        let _ = capture.grab();
        let _ = capture.grab_region(x, y, w, h);
    }
    let mut lcu = LcuClient::new()?;
    let data_origin = crate::data::data_origin();
    let mut champion: Option<ChampionContext> = None;
    let mut next_champion_check = Instant::now();

    let mut phase = String::new();
    let mut next_phase_check = Instant::now();
    let mut ready_check_handled = false;
    let mut ready_check_error_logged = false;
    let mut active_until = Instant::now();
    let mut last_complete: Option<Instant> = None;
    let mut shown = false;
    let mut announced_localhost_fallback = false;
    let mut last_ocr_log = String::new();
    let mut last_layout: Option<OverlayLayout> = None;
    let mut last_layout_signature = String::new();
    let mut focus_lost_logged = false;
    let mut pending_frame: Option<RawImage> = None;
    let mut next_probe = Instant::now();
    let mut next_full_gate = Instant::now();
    let mut probe_error_logged = false;

    loop {
        while let Ok(new_table) = data_receiver.try_recv() {
            logging::write(&format!(
                "[data] activated {} ({} augments)",
                new_table.data_version.as_deref().unwrap_or("unknown"),
                new_table.len()
            ));
            table = new_table;
        }

        let now = Instant::now();
        if now >= next_phase_check {
            match lcu.phase() {
                Ok(current) => {
                    if current != phase {
                        logging::write(&format!("[lcu] phase -> {current}"));
                        ready_check_handled = false;
                        ready_check_error_logged = false;
                    }
                    phase = current;
                    announced_localhost_fallback = false;

                    if phase == READY_CHECK_PHASE
                        && auto_accept.load(Ordering::Relaxed)
                        && !ready_check_handled
                    {
                        match lcu.accept_ready_check() {
                            Ok(()) => {
                                ready_check_handled = true;
                                logging::write("[auto-accept] ready check accepted");
                            }
                            Err(error) => {
                                if !ready_check_error_logged {
                                    logging::write(&format!(
                                        "[auto-accept] accept failed: {error:#}"
                                    ));
                                    ready_check_error_logged = true;
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    if !announced_localhost_fallback {
                        logging::write(&format!("[lcu] {error:#}"));
                        announced_localhost_fallback = true;
                    }
                    phase = "Unavailable".to_string();
                }
            }
            next_phase_check = Instant::now() + PHASE_POLL_INTERVAL;
        }

        if phase != "InProgress" {
            if shown {
                let _ = sender.send(OverlayUpdate::Hide);
                shown = false;
            }
            active_until = Instant::now();
            last_complete = None;
            last_ocr_log.clear();
            last_layout = None;
            last_layout_signature.clear();
            pending_frame = None;
            champion = None;
            next_champion_check = Instant::now();
            next_probe = Instant::now();
            next_full_gate = Instant::now();
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }

        if !crate::capture::game_window_is_foreground() {
            // The player Alt+Tabbed out; never leave the overlay hovering over
            // the desktop, and skip capture/OCR until the game is focused again.
            if !focus_lost_logged {
                logging::write("[focus] game not foreground; overlay hidden");
                focus_lost_logged = true;
            }
            if shown {
                let _ = sender.send(OverlayUpdate::Hide);
                shown = false;
            }
            last_complete = None;
            last_ocr_log.clear();
            last_layout = None;
            last_layout_signature.clear();
            pending_frame = None;
            next_probe = Instant::now();
            next_full_gate = Instant::now();
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        if focus_lost_logged {
            logging::write("[focus] game foreground; resuming");
            focus_lost_logged = false;
        }

        if champion.is_none() && Instant::now() >= next_champion_check {
            next_champion_check = Instant::now() + Duration::from_secs(2);
            if let Some(live) = crate::live_client::fetch_live_champion()
                && let Some(version) = table.data_version.clone()
            {
                let client = reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(10))
                    .build();
                if let Ok(client) = client {
                    let _ = crate::data::ensure_champion_assets(
                        &client,
                        &data_origin,
                        &version,
                        &data_dir,
                    );
                    let roster = crate::data::load_champion_roster(&data_dir, &version).ok();
                    let champion_id = live.champion_id.or_else(|| {
                        let name = live.champion_name.as_deref()?;
                        roster.as_ref()?.find(name)
                    });
                    if let Some(champion_id) = champion_id {
                        match crate::data::ensure_champion_shard(
                            &client,
                            &data_origin,
                            &version,
                            champion_id,
                            &data_dir,
                        ) {
                            Ok(Some(shard)) => {
                                let name = live
                                    .champion_name
                                    .clone()
                                    .unwrap_or_else(|| format!("champion {champion_id}"));
                                logging::write(&format!(
                                    "[champion] {name} (id {}) shard {} loaded ({} augments)",
                                    shard.champion_id,
                                    shard.data_version.as_deref().unwrap_or("?"),
                                    shard.augments.len()
                                ));
                                champion = Some(ChampionContext { shard });
                            }
                            Ok(None) => logging::write(&format!(
                                "[champion] id {champion_id} shard not found; using global data"
                            )),
                            Err(error) => {
                                logging::write(&format!("[champion] shard load failed: {error:#}"))
                            }
                        }
                    }
                }
            }
        }

        if capture.is_none() {
            capture = Capture::primary().ok();
            if let Some(capture) = &capture
                && let Ok((width, height)) = capture.size()
            {
                let (x, y, w, h) = crate::ocr::probe::probe_rect(width, height);
                let _ = capture.grab_probe_region(x, y, w, h);
            }
        }
        let Some(capture) = capture.as_ref() else {
            logging::write("[capture] no capture source available");
            std::thread::sleep(Duration::from_millis(1000));
            continue;
        };

        let active = Instant::now() < active_until;
        if active {
            let started = Instant::now();
            let frame = if let Some(frame) = pending_frame.take() {
                frame
            } else {
                match capture.grab() {
                    Ok(frame) => frame,
                    Err(error) => {
                        logging::write(&format!("[capture] {error:#}"));
                        std::thread::sleep(Duration::from_millis(1000));
                        continue;
                    }
                }
            };

            match analyze(&frame, &table, &mut engine) {
                Ok(mut result) if result.is_augment_phase => {
                    if let Some(context) = &champion {
                        crate::recommend::apply_champion(&mut result, &context.shard, &table);
                    }
                    let now = Instant::now();
                    last_complete = Some(now);
                    active_until = now + ACTIVE_HOLD;
                    let signature = result
                        .augments
                        .iter()
                        .map(|augment| augment.name.as_str())
                        .collect::<Vec<_>>()
                        .join(" / ");
                    let detail = result
                        .augments
                        .iter()
                        .map(|augment| match augment.recommend_score {
                            Some(score) => format!(
                                "{}({}{:.0})",
                                augment.name,
                                crate::recommend::label_for_score(score),
                                (score * 100.0).round()
                            ),
                            None => augment.name.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(" | ");
                    if detail != last_ocr_log {
                        logging::write(&format!(
                            "[augment] complete: {detail}  (ocr {:.0}ms, total {:.0}ms)",
                            result.ocr_ms, result.analysis_ms
                        ));
                        last_ocr_log = detail;
                    }
                    // Freeze the measured card edges while the same augment set
                    // is shown. Hovering a card brightens its glow and would
                    // otherwise make the labels constantly resize.
                    let layout = if last_layout_signature == signature {
                        last_layout
                            .clone()
                            .unwrap_or_else(|| OverlayLayout::from_spans(&result.card_edges))
                    } else {
                        last_layout_signature = signature;
                        let layout = OverlayLayout::from_spans(&result.card_edges);
                        last_layout = Some(layout.clone());
                        layout
                    };
                    let _ = sender.send(OverlayUpdate::Show {
                        slots: to_slots(&result),
                        layout,
                    });
                    shown = true;
                }
                Ok(result) => {
                    let screen_gone = result.gate.ocr_skipped_reason.is_some()
                        || !result.gate.title_activity.likely
                        || result
                            .gate
                            .reroll_buttons
                            .as_ref()
                            .map(|buttons| !buttons.visible)
                            .unwrap_or(true);

                    if screen_gone {
                        // The selection UI is gone (an augment was picked). Hide
                        // at once instead of keeping the old labels for seconds.
                        if shown {
                            logging::write("[augment] screen closed; hiding");
                            let _ = sender.send(OverlayUpdate::Hide);
                            shown = false;
                        }
                        last_complete = None;
                        last_layout = None;
                        last_layout_signature.clear();
                        last_ocr_log.clear();
                        active_until = Instant::now();
                        pending_frame = None;
                        next_probe = Instant::now();
                        next_full_gate = Instant::now();
                    } else {
                        if result.card_count > 0 {
                            let signature = result
                                .slots
                                .iter()
                                .map(|slot| format!("{}:{}", slot.slot + 1, slot.text))
                                .collect::<Vec<_>>()
                                .join(" | ");
                            if signature != last_ocr_log {
                                logging::write(&format!(
                                    "[augment] partial {}/{}: {signature}  (ocr {:.0}ms, total {:.0}ms)",
                                    result.card_count,
                                    result.slot_count,
                                    result.ocr_ms,
                                    result.analysis_ms
                                ));
                                last_ocr_log = signature;
                            }
                        }
                        if let Some(completed) = last_complete {
                            if shown && completed.elapsed() > OVERLAY_GRACE {
                                let _ = sender.send(OverlayUpdate::Hide);
                                shown = false;
                            }
                            if completed.elapsed() > ACTIVE_HOLD {
                                active_until = Instant::now();
                                last_complete = None;
                                pending_frame = None;
                                next_probe = Instant::now();
                                next_full_gate = Instant::now();
                            }
                        }
                    }
                }
                Err(error) => {
                    logging::write(&format!("[ocr] {error:#}"));
                }
            }
            sleep_remaining(started, ACTIVE_INTERVAL);
        } else {
            // Cheap high-frequency probe: only a small region around the card
            // tops, 10 times per second. A full frame is captured only when the
            // probe fires (or as a once-per-second safety fallback).
            let now = Instant::now();
            if now < next_probe {
                std::thread::sleep(next_probe - now);
                continue;
            }
            next_probe = now + PROBE_INTERVAL;

            let (width, height) = capture.size()?;
            let (px, py, pw, ph) = crate::ocr::probe::probe_rect(width, height);
            let probe_hit = match capture.grab_probe_region(px, py, pw, ph) {
                Ok(region) => crate::ocr::probe::augment_probe(&region),
                Err(error) => {
                    if !probe_error_logged {
                        logging::write(&format!("[probe] {error:#}"));
                        probe_error_logged = true;
                    }
                    false
                }
            };
            let fallback_due = now >= next_full_gate;
            if !probe_hit && !fallback_due {
                continue;
            }

            let started = Instant::now();
            let frame = match capture.grab() {
                Ok(frame) => frame,
                Err(error) => {
                    logging::write(&format!("[capture] {error:#}"));
                    std::thread::sleep(Duration::from_millis(1000));
                    continue;
                }
            };
            let gate_frame = frame.resize(640, 360);
            let result = gate(&gate_frame);
            next_full_gate = now + FULL_GATE_FALLBACK;
            if result.likely && result.reroll_visible {
                logging::write("[gate] augment UI confirmed; OCR starting");
                active_until = Instant::now() + ACTIVE_HOLD;
                pending_frame = Some(frame);
                // No sleep: the next iteration analyzes this exact frame.
            } else {
                sleep_remaining(started, PROBE_INTERVAL);
            }
        }
    }
}

fn to_slots(result: &AnalysisResult) -> Vec<SlotView> {
    result
        .augments
        .iter()
        .map(|augment| SlotView {
            name: augment.name.clone(),
            win_rate: augment.win_rate,
            pick_rate: augment.pick_rate,
            tier: augment.tier,
            rarity: augment.rarity,
            recommend_score: augment.recommend_score.map(|score| score as f32),
        })
        .collect()
}

fn sleep_remaining(started: Instant, interval: Duration) {
    if let Some(remaining) = interval.checked_sub(started.elapsed()) {
        std::thread::sleep(remaining);
    }
}
