#[derive(Debug, Clone, Copy)]
pub struct AugmentCardLayout {
    pub slot_count: usize,
    pub card_width_ratio: f64,
    pub gap_ratio: f64,
    pub modern: bool,
}

pub const LEGACY_THREE_CARD_LAYOUT: AugmentCardLayout = AugmentCardLayout {
    slot_count: 3,
    card_width_ratio: 0.168,
    gap_ratio: 0.0175,
    modern: false,
};

pub const FOUR_CARD_LAYOUT: AugmentCardLayout = AugmentCardLayout {
    slot_count: 4,
    card_width_ratio: 0.174,
    gap_ratio: 0.026,
    modern: true,
};

pub const COMPACT_FOUR_CARD_LAYOUT: AugmentCardLayout = AugmentCardLayout {
    slot_count: 4,
    card_width_ratio: LEGACY_THREE_CARD_LAYOUT.card_width_ratio,
    gap_ratio: LEGACY_THREE_CARD_LAYOUT.gap_ratio,
    modern: true,
};

pub const THREE_CARD_LAYOUT: AugmentCardLayout = AugmentCardLayout {
    slot_count: 3,
    card_width_ratio: FOUR_CARD_LAYOUT.card_width_ratio,
    gap_ratio: FOUR_CARD_LAYOUT.gap_ratio,
    modern: true,
};

pub const ALL_LAYOUTS: [AugmentCardLayout; 4] = [
    FOUR_CARD_LAYOUT,
    LEGACY_THREE_CARD_LAYOUT,
    THREE_CARD_LAYOUT,
    COMPACT_FOUR_CARD_LAYOUT,
];

#[derive(Debug, Clone)]
pub struct Geometry {
    pub card_width: f64,
    pub card_gap: f64,
    pub group_left: f64,
}

pub fn geometry(width: f64, layout: AugmentCardLayout) -> Geometry {
    let card_width = width * layout.card_width_ratio;
    let card_gap = width * layout.gap_ratio;
    let group_width =
        card_width * layout.slot_count as f64 + card_gap * (layout.slot_count as f64 - 1.0);
    Geometry {
        card_width,
        card_gap,
        group_left: (width - group_width) / 2.0,
    }
}

#[derive(Debug, Clone)]
pub struct Region {
    pub name: String,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub sharpen: bool,
}

/// Title crops fed to the recognition model (mirrors createPaddleOcrTitleRegions).
pub fn title_regions(width: f64, height: f64, layout: AugmentCardLayout) -> Vec<Region> {
    let geom = geometry(width, layout);
    (0..layout.slot_count)
        .map(|index| Region {
            name: format!("paddleocr-card-title-{}", index + 1),
            left: geom.group_left
                + index as f64 * (geom.card_width + geom.card_gap)
                + geom.card_width * 0.02,
            top: height * if layout.modern { 0.375 } else { 0.35 },
            width: geom.card_width * 0.96,
            height: height * if layout.modern { 0.052 } else { 0.095 },
            scale: 3.0,
            sharpen: layout.modern,
        })
        .collect()
}

/// Slightly narrower title crops used only for the activity gate.
pub fn individual_title_regions(width: f64, height: f64, layout: AugmentCardLayout) -> Vec<Region> {
    let geom = geometry(width, layout);
    (0..layout.slot_count)
        .map(|index| Region {
            name: format!("card-title-{}", index + 1),
            left: geom.group_left
                + index as f64 * (geom.card_width + geom.card_gap)
                + geom.card_width * 0.08,
            top: height * if layout.modern { 0.38 } else { 0.37 },
            width: geom.card_width * 0.84,
            height: height * if layout.modern { 0.05 } else { 0.07 },
            scale: 3.0,
            sharpen: false,
        })
        .collect()
}

pub fn reroll_button_regions(width: f64, height: f64, layout: AugmentCardLayout) -> Vec<Region> {
    let geom = geometry(width, layout);
    (0..layout.slot_count)
        .map(|index| Region {
            name: format!("augment-reroll-button-{}", index + 1),
            left: geom.group_left
                + index as f64 * (geom.card_width + geom.card_gap)
                + geom.card_width * if layout.modern { 0.37 } else { 0.56 },
            top: height * if layout.modern { 0.695 } else { 0.63 },
            width: geom.card_width * if layout.modern { 0.29 } else { 0.34 },
            height: height * if layout.modern { 0.05 } else { 0.045 },
            scale: 1.0,
            sharpen: false,
        })
        .collect()
}
