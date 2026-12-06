mod analyze;
mod capture;
mod data;
mod image_raw;
mod lcu;
mod live_client;
mod logging;
mod ocr;
mod overlay;
mod recommend;
mod settings;
mod worker;

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn main() -> Result<()> {
    logging::init();
    logging::write(&format!(
        "[start] aramgg-lite v{}",
        env!("CARGO_PKG_VERSION")
    ));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(
        args.first().map(String::as_str),
        None | Some("run") | Some("preview")
    ) {
        #[cfg(windows)]
        logging::hide_owned_console();
    }
    if matches!(args.first().map(String::as_str), None | Some("run"))
        && !logging::acquire_single_instance()
    {
        logging::write("another ARAMGG Lite instance is already running; exiting.");
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("analyze") => {
            let path = args.get(1).context("usage: aramgg-lite analyze <image>")?;
            run_analyze(PathBuf::from(path))
        }
        Some("gate") => {
            let path = args.get(1).context("usage: aramgg-lite gate <image>")?;
            run_gate(PathBuf::from(path))
        }
        Some("bench") => {
            let dir = args
                .get(1)
                .context("usage: aramgg-lite bench <fixture-dir>")?;
            run_bench(PathBuf::from(dir))
        }
        Some("dump") => {
            let path = args
                .get(1)
                .context("usage: aramgg-lite dump <image> <out-dir>")?;
            let out = args
                .get(2)
                .context("usage: aramgg-lite dump <image> <out-dir>")?;
            run_dump(PathBuf::from(path), PathBuf::from(out))
        }
        Some("capture") => {
            let out = args
                .get(1)
                .context("usage: aramgg-lite capture <out.png>")?;
            run_capture(PathBuf::from(out))
        }
        Some("preview") => run_preview(),
        Some("lcu") => run_lcu(),
        Some("accept") => run_accept(),
        Some("auto-accept") => run_auto_accept(args.get(1).map(String::as_str)),
        Some("windows") => run_windows(),
        Some("focus") => {
            println!("{}", capture::foreground_window_title());
            Ok(())
        }
        Some("probe-bench") => run_probe_bench(),
        Some("gdi-capture") => {
            let out = args
                .get(1)
                .context("usage: aramgg-lite gdi-capture <out.png>")?;
            let (x, y, width, height) = capture::primary_monitor_bounds()?;
            let image = capture::gdi_capture(x, y, width, height)?;
            image_raw::debug_write(&image, out)?;
            println!("captured {}x{} -> {}", image.width, image.height, out);
            Ok(())
        }
        Some("probe-image") => {
            let path = args
                .get(1)
                .context("usage: aramgg-lite probe-image <image>")?;
            let image = image_raw::RawImage::from_path(path)?;
            let (x, y, width, height) =
                ocr::probe::probe_rect(image.width as u32, image.height as u32);
            let region = image.crop(x as f64, y as f64, width as f64, height as f64);
            println!(
                "probe={} region={}x{} at {},{}",
                ocr::probe::augment_probe(&region),
                width,
                height,
                x,
                y
            );
            Ok(())
        }
        Some("layouts") => {
            let path = args.get(1).context("usage: aramgg-lite layouts <image>")?;
            run_layouts(PathBuf::from(path))
        }
        Some("data-info") => run_data_info(),
        Some("update-data") => run_update_data(),
        Some("champion-data") => {
            let id: u32 = args
                .get(1)
                .context("usage: aramgg-lite champion-data <champion-id>")?
                .parse()
                .context("champion id must be an integer")?;
            run_champion_data(id)
        }
        Some("live-champion") => {
            println!("{:?}", live_client::fetch_live_champion());
            Ok(())
        }
        Some("capture-window") => {
            let needle = args
                .get(1)
                .context("usage: aramgg-lite capture-window <title-substring> <out.png>")?;
            let out = args
                .get(2)
                .context("usage: aramgg-lite capture-window <title-substring> <out.png>")?;
            run_capture_window(needle, PathBuf::from(out))
        }
        Some("run") | None => run_app(),
        Some(other) => {
            eprintln!("unknown command: {other}");
            print_help();
            Ok(())
        }
    }
}

fn print_help() {
    println!("aramgg-lite");
    println!("  run               start the LCU + OCR + overlay loop (default)");
    println!("  lcu               discover LCU credentials and print the current phase");
    println!("  accept            accept the current ready check once (testing)");
    println!("  auto-accept <on|off>  persist the auto-accept setting");
    println!("  analyze <image>   run the full augment recognition pipeline");
    println!("  gate <image>      run the cheap pixel gate only");
    println!("  bench <dir>       run the fixture manifest under <dir>");
    println!("  capture <out.png> grab the primary monitor and print the gate result");
    println!("  dump <image> <dir> write the three prepared OCR crops");
}

fn resources_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let candidates = [
        exe.parent().map(|dir| dir.join("resources")),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.join("ocr").join("rec.onnx").exists() {
            return Ok(candidate);
        }
    }
    bail!("resources directory with ocr/rec.onnx not found")
}

fn run_analyze(path: PathBuf) -> Result<()> {
    let resources = resources_dir()?;
    let augments = data::AugmentTable::load(resources.join("augments.json"))?;
    let mut engine = ocr::engine::RecEngine::new(
        resources.join("ocr").join("rec.onnx"),
        resources.join("ocr").join("rec.yml"),
    )?;
    let image = image_raw::RawImage::from_path(&path)?;
    let started = Instant::now();
    let result = analyze::analyze(&image, &augments, &mut engine)?;
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    println!("{}", serde_json::to_string_pretty(&result)?);
    eprintln!(
        "{}x{} slots={} cards={} elapsed={elapsed:.1}ms",
        image.width,
        image.height,
        result.slot_count,
        result.augments.len()
    );
    Ok(())
}

fn run_gate(path: PathBuf) -> Result<()> {
    let image = image_raw::RawImage::from_path(&path)?;
    let started = Instant::now();
    let result = analyze::gate(&image);
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    println!("{}", serde_json::to_string_pretty(&result)?);
    eprintln!("{}x{} elapsed={elapsed:.1}ms", image.width, image.height);
    Ok(())
}

fn run_dump(path: PathBuf, out: PathBuf) -> Result<()> {
    std::fs::create_dir_all(&out)?;
    let image = image_raw::RawImage::from_path(&path)?;
    let layout =
        ocr::frame_gate::detect_layout(&image).unwrap_or(ocr::layout::LEGACY_THREE_CARD_LAYOUT);
    let rows = ocr::preprocess::title_rows(&image, layout);
    for row in &rows {
        let raw_path = out.join(format!("slot-{}-raw.png", row.slot + 1));
        image_raw::debug_write(&row.raw, &raw_path)?;
        let rec = ocr::preprocess::to_rec_tensor(&row.raw);
        let rec_image = image_raw::RawImage::from_rgb(rec.width, rec.height, {
            let mut rgb = Vec::with_capacity(rec.width * rec.height * 3);
            let plane = rec.width * rec.height;
            for index in 0..plane {
                let b = ((rec.data[index] * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
                let g = ((rec.data[plane + index] * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
                let r = ((rec.data[plane * 2 + index] * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
                rgb.push(r);
                rgb.push(g);
                rgb.push(b);
            }
            rgb
        });
        image_raw::debug_write(
            &rec_image,
            out.join(format!("slot-{}-rec.png", row.slot + 1)),
        )?;
        println!(
            "slot {} rect={:?} raw={}x{} rec={}x{}",
            row.slot + 1,
            row.rect,
            row.raw.width,
            row.raw.height,
            rec.width,
            rec.height
        );
    }
    Ok(())
}

fn run_app() -> Result<()> {
    let resources = resources_dir()?;
    let app_settings = settings::load();
    let auto_accept = Arc::new(AtomicBool::new(app_settings.auto_accept));
    let (sender, receiver) = std::sync::mpsc::channel();
    worker::spawn(sender, resources, Arc::clone(&auto_accept));

    let (monitor_x, monitor_y, monitor_width, _monitor_height) =
        capture::primary_monitor_bounds().unwrap_or((0, 0, 1920, 1080));
    let scale = system_scale();
    let size = [monitor_width as f32 / scale, 104.0_f32];
    let position = [monitor_x as f32 / scale, monitor_y as f32 / scale + 56.0];

    logging::write("ARAMGG Lite running. Ctrl+Alt+H toggles the overlay, Ctrl+Alt+Q quits.");
    logging::write(&format!(
        "auto-accept: {} (Ctrl+Alt+A toggles, settings: {})",
        if app_settings.auto_accept {
            "on"
        } else {
            "off"
        },
        settings::path().display()
    ));
    overlay::run(receiver, position, size, auto_accept)
        .map_err(|error| anyhow::anyhow!("overlay failed: {error}"))
}

fn run_lcu() -> Result<()> {
    let auth = lcu::discover_auth()?;
    println!("discovered LCU on port {}", auth.port);
    let phase = lcu::probe_phase(&auth)?;
    println!("gameflow phase: {phase}");
    Ok(())
}

fn run_accept() -> Result<()> {
    let mut client = lcu::LcuClient::new()?;
    client.accept_ready_check()?;
    println!("ready check accepted");
    Ok(())
}

fn run_auto_accept(mode: Option<&str>) -> Result<()> {
    let enabled = match mode {
        Some("on" | "1" | "true") => true,
        Some("off" | "0" | "false") => false,
        _ => bail!("usage: aramgg-lite auto-accept <on|off>"),
    };
    settings::set_auto_accept(enabled)?;
    println!(
        "auto-accept {} (saved to {})",
        if enabled { "on" } else { "off" },
        settings::path().display()
    );
    Ok(())
}

fn run_preview() -> Result<()> {
    let (sender, receiver) = std::sync::mpsc::channel();
    sender.send(overlay::OverlayUpdate::Show {
        slots: vec![
            overlay::SlotView {
                name: "裁决使".into(),
                win_rate: Some(0.556),
                pick_rate: Some(0.268),
                tier: Some(3),
                rarity: 1,
                recommend_score: Some(0.62),
            },
            overlay::SlotView {
                name: "超凡邪恶".into(),
                win_rate: Some(0.512),
                pick_rate: Some(0.194),
                tier: Some(2),
                rarity: 2,
                recommend_score: Some(0.55),
            },
            overlay::SlotView {
                name: "神射法师".into(),
                win_rate: Some(0.487),
                pick_rate: Some(0.133),
                tier: Some(5),
                rarity: 0,
                recommend_score: Some(0.41),
            },
        ],
        layout: overlay::OverlayLayout::from_ratios(3, 0.174, 0.026),
    })?;

    let (monitor_x, monitor_y, monitor_width, _monitor_height) =
        capture::primary_monitor_bounds().unwrap_or((0, 0, 1920, 1080));
    let scale = system_scale();
    let size = [monitor_width as f32 / scale, 104.0_f32];
    let position = [monitor_x as f32 / scale, monitor_y as f32 / scale + 56.0];
    overlay::run(receiver, position, size, Arc::new(AtomicBool::new(false)))
        .map_err(|error| anyhow::anyhow!("overlay failed: {error}"))
}

fn run_probe_bench() -> Result<()> {
    let capture = capture::Capture::primary()?;
    let (width, height) = capture.size()?;
    let regions = [
        (
            width * 8 / 100,
            height * 8 / 100,
            width * 84 / 100,
            height * 30 / 100,
        ),
        (
            width * 20 / 100,
            height * 8 / 100,
            width * 60 / 100,
            height * 30 / 100,
        ),
        (
            width * 30 / 100,
            height * 8 / 100,
            width * 40 / 100,
            height * 25 / 100,
        ),
        (
            width * 37 / 100,
            height * 10 / 100,
            width * 26 / 100,
            height * 20 / 100,
        ),
    ];
    println!("monitor {width}x{height}");
    for (index, region) in regions.iter().enumerate() {
        let mut best = Duration::from_secs(10);
        for _ in 0..3 {
            let started = Instant::now();
            let image = capture.grab_region(region.0, region.1, region.2, region.3)?;
            best = best.min(started.elapsed());
            if index == 0 {
                println!("first region {}: {}x{}", index, image.width, image.height);
            }
        }
        println!(
            "region {index}: best {best:?} size {}x{}",
            region.2, region.3
        );
    }
    for index in 0..3 {
        let started = Instant::now();
        let image = capture.grab()?;
        println!(
            "full   {index}: {:?} ({}x{})",
            started.elapsed(),
            image.width,
            image.height
        );
    }
    Ok(())
}

fn run_layouts(path: PathBuf) -> Result<()> {
    let image = image_raw::RawImage::from_path(&path)?;
    for layout in ocr::layout::ALL_LAYOUTS {
        let frames = ocr::frame_gate::has_visible_card_frames(&image, layout);
        let activity = ocr::activity::title_activity(&image, layout);
        let bright_sum: f64 = activity
            .samples
            .iter()
            .map(|sample| sample.bright_ratio)
            .sum();
        println!(
            "slots={} width={:.3} gap={:.3} modern={} frames={} strong={} weak={} bright_sum={:.4}",
            layout.slot_count,
            layout.card_width_ratio,
            layout.gap_ratio,
            layout.modern,
            frames,
            activity.strong_regions,
            activity.weak_regions,
            bright_sum
        );
    }
    Ok(())
}

fn run_data_info() -> Result<()> {
    let resources = resources_dir()?;
    let data_dir = data::data_dir();
    let table = data::load_best(&resources, &data_dir)?;
    println!(
        "version={:?} patch={:?} locale={:?} augments={}",
        table.data_version,
        table.game_patch,
        table.locale,
        table.len()
    );
    println!("data_dir={}", data_dir.display());
    Ok(())
}

fn run_update_data() -> Result<()> {
    let resources = resources_dir()?;
    let data_dir = data::data_dir();
    let current = data::load_best(&resources, &data_dir)?;
    println!("current version={:?}", current.data_version);
    match data::update_once(current.data_version.as_deref(), &data_dir)? {
        Some(table) => println!(
            "updated version={:?} augments={}",
            table.data_version,
            table.len()
        ),
        None => println!("already up to date"),
    }
    Ok(())
}

fn run_champion_data(champion_id: u32) -> Result<()> {
    let resources = resources_dir()?;
    let data_dir = data::data_dir();
    let table = data::load_best(&resources, &data_dir)?;
    let version = table
        .data_version
        .clone()
        .context("no local data version available")?;
    let origin = data::data_origin();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;
    match data::ensure_champion_shard(&client, &origin, &version, champion_id, &data_dir)? {
        Some(shard) => {
            println!(
                "champion {champion_id} shard {} augments={}",
                shard.data_version.as_deref().unwrap_or("?"),
                shard.augments.len()
            );
            let mut ranked: Vec<_> = shard
                .augments
                .iter()
                .filter_map(|(augment_id, stats)| {
                    stats.rank.map(|rank| {
                        (
                            *augment_id,
                            rank,
                            stats.total.unwrap_or(0),
                            stats.win_rate,
                            stats.pick_rate,
                            stats.games,
                        )
                    })
                })
                .collect();
            ranked.sort_by_key(|entry| entry.1);
            for entry in ranked.iter().take(8) {
                println!(
                    "  augment {} rank {}/{} wr={:?} pick={:?} games={:?}",
                    entry.0, entry.1, entry.2, entry.3, entry.4, entry.5
                );
            }
        }
        None => println!("no shard for champion {champion_id}"),
    }
    Ok(())
}

fn run_windows() -> Result<()> {
    let windows = capture::list_windows()?;
    for (title, app, minimized, width, height) in windows {
        println!("{width:>5}x{height:<5} minimized={minimized:<5} app={app:<24} title={title}");
    }
    Ok(())
}

fn run_capture_window(needle: &str, out: PathBuf) -> Result<()> {
    let image = capture::capture_window(needle)?;
    image_raw::debug_write(&image, &out)?;
    println!(
        "captured {}x{} -> {}",
        image.width,
        image.height,
        out.display()
    );
    Ok(())
}

fn system_scale() -> f32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
        let dpi = unsafe { GetDpiForSystem() };
        if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 }
    }
    #[cfg(not(windows))]
    {
        1.0
    }
}

fn run_capture(out: PathBuf) -> Result<()> {
    let capture = capture::Capture::primary()?;
    let image = capture.grab()?;
    image_raw::debug_write(&image, &out)?;
    let gate_frame = image.resize(640, 360);
    let result = analyze::gate(&gate_frame);
    println!("{}", serde_json::to_string_pretty(&result)?);
    eprintln!(
        "captured {}x{} -> {}",
        image.width,
        image.height,
        out.display()
    );
    Ok(())
}

fn run_bench(dir: PathBuf) -> Result<()> {
    let resources = resources_dir()?;
    let augments = data::AugmentTable::load(resources.join("augments.json"))?;
    let mut engine = ocr::engine::RecEngine::new(
        resources.join("ocr").join("rec.onnx"),
        resources.join("ocr").join("rec.yml"),
    )?;
    analyze::bench(&dir, &augments, &mut engine)
}
