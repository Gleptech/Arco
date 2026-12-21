use super::*;

#[test]
fn zero_radius_clears_the_entire_mask() {
    let mut pixels = vec![255; 48 * 36 * 4];
    make_corner_mask(&mut pixels, 48, 36, 0.0);
    assert!(pixels.iter().all(|&channel| channel == 0));
}

#[test]
fn corner_mask_is_symmetric_and_leaves_center_clear() {
    let (width, height) = (80, 60);
    let mut pixels = vec![0; (width * height * 4) as usize];
    make_corner_mask(&mut pixels, width, height, 25.0);
    let alpha = |x, y| pixels[((y * width + x) * 4 + 3) as usize];
    for y in 0..height {
        for x in 0..width {
            assert_eq!(alpha(x, y), alpha(width - 1 - x, y));
            assert_eq!(alpha(x, y), alpha(x, height - 1 - y));
        }
    }
    assert_eq!(alpha(0, 0), 255);
    assert_eq!(alpha(width / 2, height / 2), 0);
    assert!(pixels.chunks_exact(4).all(|pixel| pixel[..3] == [0, 0, 0]));
}

#[test]
fn slider_detents_keep_exact_anchors_and_pull_nearby_values() {
    for anchor in (0..=35).step_by(5) {
        assert_eq!(magnetic(anchor as f32), anchor as f32);
    }
    assert!(magnetic(4.5) > 4.5);
    assert!(magnetic(5.5) < 5.5);
    assert_eq!(magnetic(7.5), 7.5);
}

#[test]
fn easing_is_clamped_and_monotonic() {
    assert_eq!(smooth_glow(-0.5), 0.0);
    assert_eq!(smooth_glow(0.5), 0.5);
    assert_eq!(smooth_glow(1.5), 1.0);
    let mut last = 0.0;
    for frame in 0..=100 {
        let next = smooth_glow(frame as f32 / 100.0);
        assert!(next >= last);
        last = next;
    }
}
