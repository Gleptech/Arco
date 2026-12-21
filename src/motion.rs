//! Shared easing and slider detent calculations.

// Ease between zero and one without an abrupt change in velocity.
pub(super) fn smooth_glow(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

// Gently pull the slider toward five-pixel detents.
pub(super) fn magnetic(raw: f32) -> f32 {
    let anchor = (raw / 5.0).round() * 5.0;
    let pull = (1.0 - (raw - anchor).abs() / 1.65).max(0.0);
    raw + (anchor - raw) * pull * pull * 0.95
}
