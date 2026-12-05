use crate::image_raw::RawImage;
use crate::ocr::layout::{AugmentCardLayout, geometry};

#[derive(Debug, Clone)]
struct Run {
    start: usize,
    end: usize,
}

impl Run {
    fn center(&self) -> f64 {
        (self.start as f64 + self.end as f64) / 2.0
    }
}

/// Locate the actual left/right edges of every card by scanning the bright
/// vertical card borders. Fixed layout ratios are only used to guide the search;
/// the returned spans are measured from the current frame so the overlay stays
/// aligned even when the game changes card spacing.
pub fn detect_card_spans(image: &RawImage, layout: AugmentCardLayout) -> Option<Vec<(f32, f32)>> {
    let width = image.width as f64;
    let height = image.height as f64;
    if width < 100.0 || height < 100.0 {
        return None;
    }
    let geom = geometry(width, layout);
    let expected: Vec<(f64, f64)> = (0..layout.slot_count)
        .map(|index| {
            let left = geom.group_left + index as f64 * (geom.card_width + geom.card_gap);
            (left, left + geom.card_width)
        })
        .collect();

    let tolerance = width * 0.05;
    let mut best: Option<(f64, Vec<(f64, f64)>)> = None;

    for offset in [0.0_f64, -0.01, 0.01, -0.02, 0.02, 0.03] {
        let y = ((0.36 + offset) * height).round().clamp(0.0, height - 1.0) as usize;
        let runs = bright_runs(image, y);
        if runs.len() < layout.slot_count * 2 {
            continue;
        }

        let mut spans = Vec::with_capacity(layout.slot_count);
        let mut score = 0.0;
        let mut matched = true;
        for (expected_left, expected_right) in &expected {
            let Some(left) = nearest_run(&runs, *expected_left, tolerance) else {
                matched = false;
                break;
            };
            let Some(right) = nearest_run(&runs, *expected_right, tolerance) else {
                matched = false;
                break;
            };
            if right.start <= left.end {
                matched = false;
                break;
            }
            spans.push((left.start as f64, right.end as f64));
            score +=
                (left.center() - expected_left).abs() + (right.center() - expected_right).abs();
        }
        if !matched {
            continue;
        }

        let widths: Vec<f64> = spans.iter().map(|(left, right)| right - left).collect();
        let mean = widths.iter().sum::<f64>() / widths.len() as f64;
        let consistent = widths
            .iter()
            .all(|width| (width - mean).abs() <= mean * 0.15);
        let ordered = spans.windows(2).all(|pair| pair[0].1 < pair[1].0);
        if consistent
            && ordered
            && best
                .as_ref()
                .map(|(best_score, _)| score < *best_score)
                .unwrap_or(true)
        {
            best = Some((score, spans));
        }
    }

    best.map(|(_, spans)| {
        spans
            .into_iter()
            .map(|(left, right)| ((left / width) as f32, (right / width) as f32))
            .collect()
    })
}

fn bright_runs(image: &RawImage, y: usize) -> Vec<Run> {
    let width = image.width;
    let start_x = width * 3 / 100;
    let end_x = width * 97 / 100;
    let max_run = ((width as f64) * 0.05).max(4.0) as usize;
    let mut runs = Vec::new();
    let mut start = None;

    for x in start_x..end_x {
        let [r, g, b] = image.pixel(x, y);
        let bright = r as u32 > 120 && g as u32 > 100 && b as u32 > 55;
        if bright {
            if start.is_none() {
                start = Some(x);
            }
        } else if let Some(begin) = start.take() {
            let len = x - begin;
            if (2..=max_run).contains(&len) {
                runs.push(Run {
                    start: begin,
                    end: x - 1,
                });
            }
        }
    }
    if let Some(begin) = start {
        let len = end_x - begin;
        if (2..=max_run).contains(&len) {
            runs.push(Run {
                start: begin,
                end: end_x - 1,
            });
        }
    }
    runs
}

fn nearest_run(runs: &[Run], target: f64, tolerance: f64) -> Option<&Run> {
    runs.iter()
        .filter(|run| (run.center() - target).abs() <= tolerance)
        .min_by(|a, b| {
            (a.center() - target)
                .abs()
                .partial_cmp(&(b.center() - target).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}
