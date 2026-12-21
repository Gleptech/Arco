//! Pixel rendering for the corner mask and transient edge effects.

use super::{motion::smooth_glow, ARRIVAL_SECONDS};

const SUPERSAMPLE: i32 = 4;

pub(super) fn is_inside_rounded_rect(x: f32, y: f32, width: i32, height: i32, radius: f32) -> bool {
    let w = width as f32;
    let h = height as f32;
    let r = radius.min(w / 2.0).min(h / 2.0);

    let cx = if x < r {
        r
    } else if x > w - r {
        w - r
    } else {
        x
    };
    let cy = if y < r {
        r
    } else if y > h - r {
        h - r
    } else {
        y
    };

    let dx = x - cx;
    let dy = y - cy;

    // Pixels along the straight edges are inside; only the four corner
    // quadrants need the circle test.
    (x >= r || y >= r || dx * dx + dy * dy <= r * r)
        && (x <= w - r || y >= r || dx * dx + dy * dy <= r * r)
        && (x >= r || y <= h - r || dx * dx + dy * dy <= r * r)
        && (x <= w - r || y <= h - r || dx * dx + dy * dy <= r * r)
}

// Generate an antialiased black mask in the four corners only.
pub(super) fn make_corner_mask(pixels: &mut [u8], width: i32, height: i32, radius: f32) {
    pixels.fill(0);
    let samples = SUPERSAMPLE * SUPERSAMPLE;

    let r = radius.ceil() as i32;
    let r = r.min(width / 2).min(height / 2);
    for y in 0..r {
        for x in 0..r {
            let mut outside = 0;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let px = x as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32;
                    if !is_inside_rounded_rect(px, py, width, height, radius) {
                        outside += 1;
                    }
                }
            }

            let alpha = ((outside * 255 + samples / 2) / samples) as u8;
            // All four quadrants are symmetric; sample once and mirror alpha.
            for yy in [y, height - 1 - y] {
                for xx in [x, width - 1 - x] {
                    let index = (yy as usize * width as usize + xx as usize) * 4;
                    pixels[index + 3] = alpha;
                }
            }
        }
    }
}

// Two feathered highlights separate at the apex and follow the adjoining edges.
pub(super) fn paint_split_sweep(
    pixels: &mut [u8],
    width: i32,
    height: i32,
    radius: f32,
    progress: f32,
) {
    let radius = radius.min(width as f32 / 2.0).min(height as f32 / 2.0);
    let travel = 1.0 - (1.0 - progress).powi(2);
    let fade = smooth_glow(progress / 0.09) * (1.0 - smooth_glow((progress - 0.24) / 0.76));
    let arc_half_length = radius * std::f32::consts::FRAC_PI_4;
    let extent = (radius + 206.0).ceil() as i32;
    let edge_band = (radius + 12.0).ceil() as i32;
    let front = travel * (arc_half_length + 148.0);
    let x_end = extent.min(width / 2);
    let y_end = extent.min(height / 2);

    for y in 0..y_end {
        let row_end = if y >= edge_band {
            edge_band.min(x_end)
        } else {
            x_end
        };
        for x in 0..row_end {
            let u = x as f32 + 0.5;
            let v = y as f32 + 0.5;
            let dx = radius - u;
            let dy = radius - v;
            let (depth, along) = if dx > 0.0 && dy > 0.0 {
                (
                    radius - dx.hypot(dy),
                    (dy.atan2(dx) - std::f32::consts::FRAC_PI_4).abs() * radius,
                )
            } else {
                (u.min(v), arc_half_length + (u.max(v) - radius).max(0.0))
            };
            if !(0.0..12.0).contains(&depth) {
                continue;
            }
            let delta = along - front;
            let wave_width = if delta < 0.0 { 35.65 } else { 16.56 };
            let wave = (-(delta / wave_width).powi(2)).exp();
            let (color, alpha) = connectivity_glow(depth - 0.65, wave, fade);
            if alpha == 0 {
                continue;
            }

            let color = color.map(|value| (value + 255 * 3) / 4);
            for (px, py) in [
                (x, y),
                (width - 1 - x, y),
                (x, height - 1 - y),
                (width - 1 - x, height - 1 - y),
            ] {
                let index = (py as usize * width as usize + px as usize) * 4;
                let pixel = &mut pixels[index..index + 4];
                let contribution = alpha * (255 - u32::from(pixel[3])) / 255;
                for (channel, value) in pixel.iter_mut().zip(color) {
                    *channel += (value * contribution / 255) as u8;
                }
                pixel[3] += contribution as u8;
            }
        }
    }
}

// Single cyclic spectrum, with the first and final colors matching at the seam.
pub(super) fn arrival_color(turn: f32) -> [f32; 3] {
    // BGRA order for the layered DIB; restrained, luminous accents.
    const PALETTE: [[f32; 3]; 7] = [
        [113., 77., 255.],
        [68., 159., 255.],
        [101., 222., 249.],
        [174., 230., 91.],
        [255., 184., 72.],
        [255., 112., 121.],
        [113., 77., 255.],
    ];
    let p = turn.rem_euclid(1.0) * 6.0;
    let i = (p.floor() as usize).min(5);
    let t = smooth_glow(p - i as f32);
    std::array::from_fn(|c| PALETTE[i][c] + (PALETTE[i + 1][c] - PALETTE[i][c]) * t)
}
pub(super) fn arrival_envelope(elapsed: f32) -> f32 {
    smooth_glow(elapsed / 0.28) * (1.0 - smooth_glow((elapsed - 0.72) / (ARRIVAL_SECONDS - 0.72)))
}
// Blend a temporary spectrum along the rounded display perimeter.
pub(super) fn paint_secure_arrival(pixels: &mut [u8], w: i32, h: i32, radius: f32, elapsed: f32) {
    if w < 2 || h < 2 || !(0.0..ARRIVAL_SECONDS).contains(&elapsed) {
        return;
    }
    let envelope = arrival_envelope(elapsed);
    if envelope <= 0.0 {
        return;
    }
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let band = (r + 9.0).ceil() as i32;
    let wf = w as f32;
    let hf = h as f32;
    let rotation = 0.35 * smooth_glow(elapsed / ARRIVAL_SECONDS);
    // Only visit the perimeter bands. The centre of the overlay is untouched.
    for y in 0..h {
        let full = y < band || y >= h - band;
        let side = band.min(w / 2);
        let count = if full { w } else { 2 * side };
        let yy = y as f32 + 0.5;
        let v = yy.min(hf - yy);
        for k in 0..count {
            let x = if full || k < side {
                k
            } else {
                w - side + k - side
            };
            let xx = x as f32 + 0.5;
            let u = xx.min(wf - xx);
            let depth = if u < r && v < r {
                r - (r - u).hypot(r - v)
            } else {
                u.min(v)
            };
            if !(0.0..9.0).contains(&depth) {
                continue;
            }
            // Radial angle in normalized monitor space: precisely one spectrum
            // regardless of screen aspect ratio, with a gradual clockwise drift.
            let angle = (yy / hf - 0.5).atan2(xx / wf - 0.5);
            let color = arrival_color(angle / std::f32::consts::TAU - rotation);
            let core = (-0.5 * ((depth - 1.0) / 0.9).powi(2)).exp();
            let halo = (-0.5 * ((depth - 1.0) / 3.0).powi(2)).exp()
                * (1.0 - smooth_glow((depth - 6.0) / 3.0));
            let alpha = envelope * (0.76 * core + 0.23 * halo);
            let index = (y as usize * w as usize + x as usize) * 4;
            let pixel = &mut pixels[index..index + 4];
            // Preserve the antialiased black corner mask (premultiplied BGRA).
            let contribution = alpha * (255.0 - f32::from(pixel[3]));
            for c in 0..3 {
                pixel[c] = (f32::from(pixel[c]) + color[c] * contribution / 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            pixel[3] = (f32::from(pixel[3]) + contribution).round().min(255.0) as u8;
        }
    }
}

pub(super) fn connectivity_glow(depth: f32, flow: f32, envelope: f32) -> ([u32; 3], u32) {
    let depth = depth.abs();
    let halo = (-0.5 * (depth / 3.85).powi(2)).exp() * (1.0 - smooth_glow((depth - 8.0) / 4.0));
    let core = (-0.5 * (depth / 1.15).powi(2)).exp();
    let alpha = (255.0 * envelope * flow * (0.65 * halo + 0.32 * core)).round() as u32;
    let tint = core * 0.85;
    let blue = ((141.0 + 76.0 * flow) * (1.0 - tint) + 246.0 * tint).round() as u32;
    let green = ((120.0 + 85.0 * flow) * (1.0 - tint) + 244.0 * tint).round() as u32;
    let red = ((98.0 + 85.0 * flow) * (1.0 - tint) + 241.0 * tint).round() as u32;
    ([blue, green, red], alpha)
}
