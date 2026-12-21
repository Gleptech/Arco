//! Settings-window layout in logical 96-DPI units.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DipRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl DipRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub const fn right(self) -> i32 {
        self.x + self.w
    }
    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub const fn cx(self) -> i32 {
        self.x + self.w / 2
    }
    pub const fn inset(self, n: i32) -> Self {
        Self::new(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}
pub const S4: i32 = 4;
pub const S8: i32 = 8;
pub const S12: i32 = 12;
pub const S16: i32 = 16;
pub const S24: i32 = 24;
pub const S32: i32 = 32;
pub const SETTINGS_WIDTH: i32 = 900;
pub const SETTINGS_HEIGHT: i32 = 490;
pub const MARGIN: i32 = S24;
pub const COLUMN_GAP: i32 = S24;
pub const CARD_GAP: i32 = S12;
pub const CARD_PADDING: i32 = S16;
pub const CARD_RADIUS: i32 = S8;
pub const CONTROL_RADIUS: i32 = S4;
pub const STROKE: i32 = 1;
pub const TITLE_Y: i32 = 10; // Optical, not structural, alignment.
pub const SECTION_Y: i32 = 44;
pub const DISPLAY_LABEL: &str = "Display";
pub const APPEARANCE_LABEL: &str = "Appearance";
pub const POWER_LABEL: &str = "Rounded corners";
pub const POWER_DESCRIPTION: &str = "Soften the edges of this display";
pub const RADIUS_LABEL: &str = "Corner radius";
pub const RADIUS_DESCRIPTION: &str = "Adjust the corner curvature";
pub const AMBIENT_LABEL: &str = "Ambient Awareness";
pub const AMBIENT_DESCRIPTION: &str = "Show device and connection activity";
pub const PREVIEW_LABEL: &str = "Live display preview";
pub const RESET_LABEL: &str = "Restore default";
pub const GUIDE_LABELS: [&str; 4] = ["Microphone", "Camera", "Battery / power", "Connectivity"];
pub const TITLE_SIZE: f32 = 28.;
pub const SECTION_SIZE: f32 = 14.;
pub const HEADING_SIZE: f32 = 16.;
pub const BODY_SIZE: f32 = 14.;
pub const CAPTION_SIZE: f32 = 12.;
pub const TITLE_REGION: DipRect = DipRect::new(MARGIN, TITLE_Y, 76, 33);
pub const TOP: i32 = SECTION_Y + S32;
pub const PREVIEW_WIDTH: i32 = 420;
pub const CONTROL_X: i32 = MARGIN + PREVIEW_WIDTH + COLUMN_GAP;
pub const CONTROL_WIDTH: i32 = SETTINGS_WIDTH - MARGIN - CONTROL_X;
pub const POWER_CARD: DipRect = DipRect::new(CONTROL_X, TOP, CONTROL_WIDTH, 72);
pub const RADIUS_CARD: DipRect = DipRect::new(
    CONTROL_X,
    POWER_CARD.bottom() + CARD_GAP,
    CONTROL_WIDTH,
    140,
);
pub const AMBIENT_CARD: DipRect = DipRect::new(
    CONTROL_X,
    RADIUS_CARD.bottom() + CARD_GAP,
    CONTROL_WIDTH,
    64,
);
pub const RESET_CARD: DipRect = DipRect::new(
    CONTROL_X,
    AMBIENT_CARD.bottom() + CARD_GAP,
    CONTROL_WIDTH,
    52,
);
pub const DISPLAY_CARD: DipRect =
    DipRect::new(MARGIN, TOP, PREVIEW_WIDTH, RESET_CARD.bottom() - TOP);
pub const CARDS: [DipRect; 5] = [
    DISPLAY_CARD,
    POWER_CARD,
    RADIUS_CARD,
    AMBIENT_CARD,
    RESET_CARD,
];
pub const SELECTOR: DipRect = DipRect::new(
    DISPLAY_CARD.x + CARD_PADDING,
    TOP + S12,
    DISPLAY_CARD.w - 2 * CARD_PADDING,
    S32,
);
pub const PANEL_X: i32 = CONTROL_X + CARD_PADDING;
pub const SLIDER_END: i32 = POWER_CARD.right() - CARD_PADDING;
pub const SLIDER_WIDTH: i32 = SLIDER_END - PANEL_X;
pub const TRACK_Y: i32 = RADIUS_CARD.y + 84;
pub const TRACK_H: i32 = S4;
pub const ZONE_OUTSET: i32 = 5;
pub const ZONE_H: i32 = TRACK_H + 2 * ZONE_OUTSET;
pub const ZONE_RADIUS: i32 = 3;
pub const TICK_OFFSET: i32 = S12;
pub const TICK_SHORT: i32 = S4;
pub const TICK_LONG: i32 = 7;
pub const THUMB_DIA: i32 = 20;
pub const THUMB_INNER: i32 = THUMB_DIA - 2 * STROKE;
pub const SWITCH_W: i32 = 42;
pub const SWITCH_H: i32 = 22;
pub const SWITCH_KNOB: i32 = S16;
pub const SWITCH_INSET: i32 = (SWITCH_H - SWITCH_KNOB) / 2;
pub const VALUE_FIELD: DipRect = DipRect::new(SLIDER_END - 62, RADIUS_CARD.y + S12, 62, 28);
pub const RESET_BUTTON: DipRect =
    DipRect::new(PANEL_X, RESET_CARD.y + (RESET_CARD.h - S32) / 2, 156, S32);
pub const RESET_ICON_X: i32 = 11;
pub const RESET_ICON_Y: i32 = 8;
pub const RESET_ICON_DIA: f32 = 13.;
pub const RESET_ICON_START: f32 = 205.;
pub const RESET_ICON_SWEEP: f32 = 285.;
pub const RESET_TEXT_X: i32 = 31;
pub const RESET_TEXT_Y: i32 = 7;
pub fn reset_arrow_lines() -> [(f32, f32, f32, f32); 2] {
    let x = (RESET_BUTTON.x + RESET_ICON_X) as f32;
    let y = (RESET_BUTTON.y + 13) as f32;
    [(x, y, x, y - 6.), (x, y, x + 6., y)]
}
pub const RESET_HIT: DipRect = DipRect::new(
    RESET_BUTTON.x,
    RESET_BUTTON.y - S4,
    RESET_BUTTON.w,
    RESET_BUTTON.h + S4,
);
pub const SLIDER_HIT: DipRect = DipRect::new(PANEL_X - S8, TRACK_Y - 14, SLIDER_WIDTH + 2 * S8, 33);
pub const FOOTER_Y: i32 = RESET_CARD.bottom() + S12;
pub const FOOTER_TEXT_Y: i32 = FOOTER_Y + S12;
pub const BEZEL: i32 = 2;
pub const BODY_RADIUS: i32 = 3;
pub const SCREEN_MIN_RADIUS: f32 = 1.;
pub const STAND_RADIUS: i32 = 2;
pub const SCREEN_W_I: i32 = 362;
pub const SCREEN_H_I: i32 = 205;
pub const BODY: DipRect = DipRect::new(
    DISPLAY_CARD.cx() - SCREEN_W_I / 2 - BEZEL,
    SELECTOR.bottom() + S16,
    SCREEN_W_I + 2 * BEZEL,
    SCREEN_H_I + 2 * BEZEL,
);
pub const SCREEN: DipRect = BODY.inset(BEZEL);
pub const STEM: DipRect = DipRect::new(DISPLAY_CARD.cx() - 15, SCREEN.bottom(), 30, 34);
pub const STAND: DipRect = DipRect::new(DISPLAY_CARD.cx() - 79, STEM.bottom(), 158, 5);
pub const SCREEN_X: f32 = SCREEN.x as f32;
pub const SCREEN_Y: f32 = SCREEN.y as f32;
pub const SCREEN_W: f32 = SCREEN.w as f32;
pub const SCREEN_H: f32 = SCREEN.h as f32;
pub const fn switch_box(card: DipRect) -> DipRect {
    DipRect::new(
        SLIDER_END - SWITCH_W,
        card.y + (card.h - SWITCH_H) / 2,
        SWITCH_W,
        SWITCH_H,
    )
}
pub const fn switch_knob(switch: DipRect, active: bool) -> DipRect {
    DipRect::new(
        if active {
            switch.right() - SWITCH_INSET - SWITCH_KNOB
        } else {
            switch.x + SWITCH_INSET
        },
        switch.y + SWITCH_INSET,
        SWITCH_KNOB,
        SWITCH_KNOB,
    )
}
pub fn thumb_core(drag: bool, hover: bool) -> f32 {
    if drag {
        10.
    } else if hover {
        14.
    } else {
        12.
    }
}
