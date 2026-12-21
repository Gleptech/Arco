use super::*;

#[test]
fn drawing_and_ui_share_reset_icon_geometry() {
    for (x, y, a, b) in reset_arrow_lines() {
        for (px, py) in [(x, y), (a, b)] {
            assert!(RESET_BUTTON.contains(px as i32, py as i32));
        }
    }
    assert!(RESET_BUTTON.contains(RESET_BUTTON.x + RESET_TEXT_X, RESET_BUTTON.y + RESET_TEXT_Y));
    assert_eq!(settings_status_text(true), "Active");
    assert_eq!(settings_status_text(false), "Disabled");
}

#[test]
fn design_grid_and_hit_targets_share_geometry() {
    assert_eq!(DISPLAY_CARD.x, MARGIN);
    assert_eq!(SETTINGS_WIDTH - POWER_CARD.right(), MARGIN);
    assert_eq!(CONTROL_X - DISPLAY_CARD.right(), COLUMN_GAP);
    assert_eq!(DISPLAY_CARD.bottom(), RESET_CARD.bottom());
    for pair in [POWER_CARD, RADIUS_CARD, AMBIENT_CARD, RESET_CARD].windows(2) {
        assert_eq!(pair[1].y - pair[0].bottom(), CARD_GAP);
    }
    assert_eq!(PANEL_X - CONTROL_X, CARD_PADDING);
    assert_eq!(POWER_CARD.right() - SLIDER_END, CARD_PADDING);
    assert_eq!(hit(SELECTOR.cx(), SELECTOR.y + 1), 13);
    assert_eq!(hit(POWER_CARD.cx(), POWER_CARD.y + 1), 3);
    assert_eq!(hit(AMBIENT_CARD.cx(), AMBIENT_CARD.y + 1), 12);
    assert_eq!(hit(RESET_BUTTON.cx(), RESET_BUTTON.y + 1), 4);
    assert_eq!(hit(SLIDER_END, TRACK_Y), 6);
    assert_eq!(hit(CONTROL_X - 1, TRACK_Y), 0);
    assert_eq!(slider_position(0.), PANEL_X as f32);
    assert_eq!(slider_position(35.), SLIDER_END as f32);
    assert_eq!(SCREEN.x - BODY.x, BEZEL);
    assert_eq!(BODY.right() - SCREEN.right(), BEZEL);
    for (dpi, margin) in [(96, 24), (120, 30), (144, 36), (192, 48)] {
        assert_eq!(scaled(MARGIN, dpi), margin);
        assert_eq!(
            scaled(SETTINGS_WIDTH, dpi) - scaled(POWER_CARD.right(), dpi),
            margin
        );
    }
}

#[test]
fn private_view_requires_ten_consecutive_clicks() {
    let now = std::time::Instant::now();
    let mut s = PrivateView::new();
    for i in 0..9 {
        assert!(!s.title_click(now + std::time::Duration::from_millis(i * 100)));
    }
    assert!(s.title_click(now + std::time::Duration::from_millis(900)));
    assert_eq!(s.clicks, 0);
    assert!(!s.title_click(now + std::time::Duration::from_secs(2)));
    assert!(!s.title_click(now + std::time::Duration::from_secs(4)));
    assert_eq!(s.clicks, 1);
    assert!(title_region(28, 20));
    assert!(!title_region(110, 20));
}

#[test]
fn private_view_idle_and_transition() {
    let now = std::time::Instant::now();
    let mut s = PrivateView::new();
    s.active = true;
    s.last_input = Some(now);
    s.transition = Some((now, 0.));
    assert_eq!(s.trace(now), 0.);
    assert_eq!(s.trace(now + std::time::Duration::from_secs(1)), 1.);
    assert!(!s.expired(now + std::time::Duration::from_secs(59)));
    assert!(s.expired(now + std::time::Duration::from_secs(60)));
    s.active = false;
    s.transition = Some((now, 1.));
    assert_eq!(s.trace(now + std::time::Duration::from_secs(1)), 0.);
    assert!(!s.expired(now + std::time::Duration::from_secs(60)));
}

#[test]
fn fabrication_traces_and_restores_both_endpoints() {
    let old = [20, 30, 40, 255];
    let target = [80, 70, 60, 128];
    let ink = [60, 40, 20, 128];
    for t in [0.0, FABRICATION_ENTER, 0.5, FABRICATION_EXIT, 1.0] {
        let mut next = target;
        composite_fabrication(&mut next, &old, &ink, t);
        let expected = if t == 0.0 {
            old
        } else if t == 1.0 {
            target
        } else {
            [82, 57, 30, 255]
        };
        assert_eq!(next, expected);
    }
    assert_eq!(fabrication_trace(0.0), 0.0);
    assert_eq!(fabrication_trace(0.5), 1.0);
    assert_eq!(fabrication_trace(1.0), 0.0);
    assert!((fabrication_trace(0.225) - fabrication_trace(0.775)).abs() < 0.001);
}

#[test]
fn fabrication_fast_paths_match_reference_blending() {
    let old = [20, 30, 40, 255];
    let target = [20, 40, 60, 100];
    let slate = [45u32, 35, 20, 255];
    for t in [0.01, 0.1, 0.35, 0.5, 0.65, 0.9, 0.99] {
        let material = fabrication_material(t);
        let source = if t <= FABRICATION_ENTER { old } else { target };
        for ink in [[0u8, 0, 0, 0], [60, 40, 20, 128], [255, 128, 64, 255]] {
            let mut actual = target;
            composite_fabrication(&mut actual, &old, &ink, t);
            let mut expected = [0u8; 4];
            for c in 0..4 {
                let base =
                    (u32::from(source[c]) * (256 - material) + slate[c] * material + 128) / 256;
                expected[c] = (u32::from(ink[c]) + (base * (255 - u32::from(ink[3])) + 127) / 255)
                    .min(255) as u8;
            }
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn drawing_cycle_advances_without_reversing() {
    assert_eq!(polish::stroke_range(0.25, false), (0., 0.25));
    assert_eq!(polish::stroke_range(0.25, true), (0.75, 1.));
    assert_eq!(polish::segment_range(75., 100., 50., 30.), (25. / 30., 1.));
    assert_eq!(polish::segment_range(75., 100., 0., 50.), (1., 1.));
    for (start, end) in [(0.01, 0.42), (0.12, 0.69), (0.64, 0.99)] {
        assert_eq!(polish::stroke_stage(0., start, end, false), 0.);
        assert_eq!(polish::stroke_stage(1., start, end, false), 1.);
        assert_eq!(polish::stroke_stage(1., start, end, true), 1.);
        assert_eq!(polish::stroke_stage(0., start, end, true), 0.);
        let mut previous = 1.;
        for frame in 0..=100 {
            let remaining = polish::stroke_stage(1. - frame as f32 / 100., start, end, true);
            assert!(remaining <= previous + 0.00001);
            previous = remaining;
        }
    }
    assert_eq!(fabrication_material(1.), 0);
    assert_eq!(fabrication_material(FABRICATION_EXIT), 256);
}

#[test]
fn grid_degrades_then_recovers() {
    assert_eq!(reconstruction_block(0.0, 96), 1);
    assert_eq!(reconstruction_block(0.5, 96), 12);
    assert_eq!(reconstruction_block(1.0, 96), 1);
    assert_eq!(reconstruction_block(0.5, 144), 18);
    assert_eq!(
        reconstruction_block(0.25, 96),
        reconstruction_block(0.75, 96)
    );
}

#[test]
fn blend_is_confined_to_peak_fragmentation() {
    assert_eq!(reconstruction_blend(0.0), 0);
    assert_eq!(reconstruction_blend(0.35), 0);
    assert_eq!(reconstruction_blend(0.5), 128);
    assert_eq!(reconstruction_blend(0.65), 256);
    assert_eq!(reconstruction_blend(1.0), 256);
}

#[test]
fn transition_endpoints_preserve_full_resolution_and_partial_tiles() {
    let (w, h) = (17, 13);
    let old = vec![0u8; w * h * 4];
    let mut next = vec![255u8; old.len()];
    composite_fluent_reconstruction(&mut next, &old, w, h, 0.0, 96);
    assert!(next.iter().all(|&v| v == 0));
    next.fill(255);
    composite_fluent_reconstruction(&mut next, &old, w, h, 0.5, 96);
    assert!(next.iter().all(|&v| v == 128));
    next.fill(255);
    composite_fluent_reconstruction(&mut next, &old, w, h, 1.0, 96);
    assert!(next.iter().all(|&v| v == 255));
}

#[test]
fn averaged_tiles_remain_premultiplied_and_preserve_edges() {
    // Old opaque colors and new alpha-varying colors; 13x1 includes
    // a partial final tile at the 12-pixel peak grid.
    let mut old = [0u8; 13 * 4];
    let mut next = [0u8; 13 * 4];
    for p in old.chunks_exact_mut(4) {
        p.copy_from_slice(&[100, 50, 25, 255]);
    }
    for p in next.chunks_exact_mut(4) {
        p.copy_from_slice(&[20, 10, 5, 40]);
    }
    next[48..52].copy_from_slice(&[0, 0, 0, 0]);
    composite_fluent_reconstruction(&mut next, &old, 13, 1, 0.5, 96);
    assert_eq!(&next[0..4], &[60, 30, 15, 148]);
    assert_eq!(&next[44..48], &[60, 30, 15, 148]);
    assert_eq!(&next[48..52], &[50, 25, 13, 128]);
    assert!(next
        .chunks_exact(4)
        .all(|p| p[..3].iter().all(|&c| c <= p[3])));
}
