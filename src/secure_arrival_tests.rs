use super::*;

#[test]
fn spectrum_has_a_continuous_seam() {
    assert_eq!(arrival_color(0.0), arrival_color(1.0));
    assert_eq!(arrival_color(-0.25), arrival_color(0.75));
}

#[test]
fn envelope_enters_and_exits_smoothly() {
    assert_eq!(arrival_envelope(0.0), 0.0);
    assert_eq!(arrival_envelope(0.5), 1.0);
    assert_eq!(arrival_envelope(ARRIVAL_SECONDS), 0.0);
    assert!(arrival_envelope(1.2) > arrival_envelope(1.6));
}

#[test]
fn rainbow_leaves_center_and_opaque_corners_untouched() {
    let (w, h) = (100, 80);
    let mut pixels = vec![0; (w * h * 4) as usize];
    make_corner_mask(&mut pixels, w, h, 25.0);
    paint_secure_arrival(&mut pixels, w, h, 25.0, 0.5);
    assert_eq!(&pixels[..4], &[0, 0, 0, 255]);
    let center = ((h / 2 * w + w / 2) * 4) as usize;
    assert_eq!(&pixels[center..center + 4], &[0, 0, 0, 0]);
    let edge = (w / 2 * 4) as usize;
    assert!(pixels[edge + 3] > 0);
    assert!(pixels
        .chunks_exact(4)
        .all(|p| p[..3].iter().all(|&c| c <= p[3])));
}
