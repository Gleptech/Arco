//! GDI+ vector renderer for the settings window.

use super::*;
type P = *mut c_void;
#[repr(C)]
struct Startup {
    version: u32,
    callback: P,
    background: i32,
    codecs: i32,
}
#[repr(C)]
struct R {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const Startup, output: P) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromScan0(
        w: i32,
        h: i32,
        stride: i32,
        format: i32,
        scan: *mut u8,
        bitmap: *mut P,
    ) -> i32;
    fn GdipGetImageGraphicsContext(image: P, g: *mut P) -> i32;
    fn GdipDisposeImage(image: P) -> i32;
    fn GdipDrawLine(g: P, pen: P, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipDeleteGraphics(g: P) -> i32;
    fn GdipScaleWorldTransform(g: P, x: f32, y: f32, order: i32) -> i32;
    fn GdipSetInterpolationMode(g: P, mode: i32) -> i32;
    fn GdipSetPageUnit(g: P, unit: i32) -> i32;
    fn GdipSetSmoothingMode(g: P, mode: i32) -> i32;
    fn GdipSetTextRenderingHint(g: P, mode: i32) -> i32;
    fn GdipGraphicsClear(g: P, color: u32) -> i32;
    fn GdipCreateSolidFill(color: u32, b: *mut P) -> i32;
    fn GdipDeleteBrush(b: P) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut P) -> i32;
    fn GdipDeletePen(pen: P) -> i32;
    fn GdipDrawArc(g: P, pen: P, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipCreatePath(mode: i32, p: *mut P) -> i32;
    fn GdipDeletePath(p: P) -> i32;
    fn GdipAddPathArc(p: P, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipClosePathFigure(p: P) -> i32;
    fn GdipFillPath(g: P, b: P, p: P) -> i32;
    fn GdipFillRectangle(g: P, b: P, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreateFontFamilyFromName(name: *const u16, collection: P, f: *mut P) -> i32;
    fn GdipDeleteFontFamily(f: P) -> i32;
    fn GdipCreateFont(f: P, size: f32, style: i32, unit: i32, font: *mut P) -> i32;
    fn GdipDeleteFont(font: P) -> i32;
    fn GdipCreateStringFormat(attributes: i32, language: u16, format: *mut P) -> i32;
    fn GdipSetStringFormatAlign(format: P, align: i32) -> i32;
    fn GdipDeleteStringFormat(format: P) -> i32;
    fn GdipSaveGraphics(g: P, state: *mut u32) -> i32;
    fn GdipRestoreGraphics(g: P, state: u32) -> i32;
    fn GdipSetClipRect(g: P, x: f32, y: f32, w: f32, h: f32, mode: i32) -> i32;
    fn GdipMeasureString(
        g: P,
        text: *const u16,
        len: i32,
        font: P,
        rect: *const R,
        format: P,
        bounds: *mut R,
        fitted: *mut i32,
        lines: *mut i32,
    ) -> i32;
    fn GdipDrawString(
        g: P,
        text: *const u16,
        len: i32,
        font: P,
        rect: *const R,
        format: P,
        brush: P,
    ) -> i32;

}
thread_local! {
    static REVEAL_GDI_TOKEN: Cell<usize> = const { Cell::new(0) };
}
unsafe fn startup_token() -> Option<usize> {
    let mut token = 0;
    (GdiplusStartup(
        &mut token,
        &Startup {
            version: 1,
            callback: ptr::null_mut(),
            background: 0,
            codecs: 0,
        },
        ptr::null_mut(),
    ) == 0)
        .then_some(token)
}
pub(super) unsafe fn begin_reveal_session() {
    REVEAL_GDI_TOKEN.with(|v| {
        if v.get() == 0 {
            if let Some(token) = startup_token() {
                v.set(token);
            }
        }
    });
}
pub(super) unsafe fn end_reveal_session() {
    let token = REVEAL_GDI_TOKEN.with(|v| v.replace(0));
    if token != 0 {
        GdiplusShutdown(token);
    }
}
struct GdiLease(usize);
impl GdiLease {
    unsafe fn acquire() -> Option<Self> {
        if REVEAL_GDI_TOKEN.with(Cell::get) != 0 {
            Some(Self(0))
        } else {
            startup_token().map(Self)
        }
    }
}
impl Drop for GdiLease {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                GdiplusShutdown(self.0);
            }
        }
    }
}
unsafe fn path(x: f32, y: f32, w: f32, h: f32, r: f32) -> P {
    let mut p = ptr::null_mut();
    if GdipCreatePath(0, &mut p) != 0 {
        return p;
    }
    let d = 2.0 * r.min(w / 2.0).min(h / 2.0);
    GdipAddPathArc(p, x, y, d, d, 180., 90.);
    GdipAddPathArc(p, x + w - d, y, d, d, 270., 90.);
    GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0., 90.);
    GdipAddPathArc(p, x, y + h - d, d, d, 90., 90.);
    GdipClosePathFigure(p);
    p
}
unsafe fn rect(g: P, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
    fill(g, x, y, w, h, r, 0xff000000 | color);
}
unsafe fn fill(g: P, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
    if w <= 0. || h <= 0. {
        return;
    }
    let mut b = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut b) != 0 {
        return;
    }
    if r <= 0. {
        GdipFillRectangle(g, b, x, y, w, h);
    } else {
        let p = path(x, y, w, h, r);
        if !p.is_null() {
            GdipFillPath(g, b, p);
            GdipDeletePath(p);
        }
    }
    GdipDeleteBrush(b);
}
unsafe fn corner_label(g: P, f: P, i: usize, t: &str, color: u32) {
    let mut fmt = ptr::null_mut();
    let mut font = ptr::null_mut();
    let mut brush = ptr::null_mut();
    if GdipCreateStringFormat(0, 0, &mut fmt) == 0 {
        GdipSetStringFormatAlign(fmt, if i % 2 == 0 { 0 } else { 2 });
        if GdipCreateFont(f, 11., 0, 2, &mut font) == 0
            && GdipCreateSolidFill(color, &mut brush) == 0
        {
            let label = wide(t);
            GdipDrawString(
                g,
                label.as_ptr(),
                (label.len() - 1) as i32,
                font,
                &R {
                    x: if i % 2 == 0 {
                        SCREEN_X + 25.
                    } else {
                        SCREEN_X + SCREEN_W - 193.
                    },
                    y: if i < 2 {
                        SCREEN_Y + 22.
                    } else {
                        SCREEN_Y + SCREEN_H - 42.
                    },
                    w: 168.,
                    h: 24.,
                },
                fmt,
                brush,
            );
        }
        if !brush.is_null() {
            GdipDeleteBrush(brush);
        }
        if !font.is_null() {
            GdipDeleteFont(font);
        }
        GdipDeleteStringFormat(fmt);
    }
}
unsafe fn text(g: P, f: P, x: f32, y: f32, t: &str, size: f32, color: u32) {
    type_text(g, f, x, y, t, size, color, 0);
}
unsafe fn heading(g: P, f: P, x: f32, y: f32, t: &str, size: f32, color: u32) {
    type_text(g, f, x, y, t, size, color, 1);
}
unsafe fn type_text(g: P, f: P, x: f32, y: f32, t: &str, size: f32, color: u32, style: i32) {
    let mut font = ptr::null_mut();
    let mut b = ptr::null_mut();
    if GdipCreateFont(f, size, style, 2, &mut font) != 0
        && GdipCreateFont(f, size, 0, 2, &mut font) != 0
    {
        return;
    }
    if GdipCreateSolidFill(0xff000000 | color, &mut b) == 0 {
        let t = wide(t);
        GdipDrawString(
            g,
            t.as_ptr(),
            (t.len() - 1) as i32,
            font,
            &R {
                x,
                y,
                w: 400.,
                h: 32.,
            },
            ptr::null_mut(),
            b,
        );
        GdipDeleteBrush(b);
    }
    GdipDeleteFont(font);
}
unsafe fn card(g: P, t: FluentTheme, mica: bool, x: f32, y: f32, w: f32, h: f32) {
    let mica = mica && !t.high_contrast;
    fill(
        g,
        x,
        y,
        w,
        h,
        CARD_RADIUS as f32,
        (if mica { 0x50000000 } else { 0xff000000 }) | t.stroke,
    );
    // Opaque inset on fallback; gently tinted inner surface on Mica.
    fill(
        g,
        x + STROKE as f32,
        y + STROKE as f32,
        w - 2. * STROKE as f32,
        h - 2. * STROKE as f32,
        (CARD_RADIUS - STROKE) as f32,
        (if mica { 0xc8000000 } else { 0xff000000 }) | t.surface,
    );
}
unsafe fn rect_box(g: P, b: DipRect, r: i32, color: u32) {
    rect(
        g, b.x as f32, b.y as f32, b.w as f32, b.h as f32, r as f32, color,
    );
}
unsafe fn monitor_chassis(g: P, t: FluentTheme) {
    let metal = if t.dark { 0x535960 } else { 0x777e85 };
    rect_box(g, STEM, STAND_RADIUS, metal);
    rect_box(g, STAND, STAND_RADIUS, metal);
    rect_box(
        g,
        BODY,
        BODY_RADIUS,
        if t.dark { 0x60666d } else { 0x42474c },
    );
    rect_box(g, BODY.inset(STROKE), BODY_RADIUS - STROKE, 0x15171a);
}

unsafe fn line(g: P, color: u32, x1: f32, y1: f32, x2: f32, y2: f32) {
    let mut pen = ptr::null_mut();
    if GdipCreatePen1(0xff000000 | color, 1.5, 2, &mut pen) == 0 {
        GdipDrawLine(g, pen, x1, y1, x2, y2);
        GdipDeletePen(pen);
    }
}
fn control_fill(t: FluentTheme, id: i32) -> u32 {
    if PRESSED.with(Cell::get) == id {
        t.pressed
    } else if HOVER.with(Cell::get) == id {
        t.hover
    } else {
        t.control
    }
}
unsafe fn control(g: P, t: FluentTheme, id: i32, x: f32, y: f32, w: f32, h: f32) {
    rect(g, x, y, w, h, CONTROL_RADIUS as f32, t.stroke);
    rect(
        g,
        x + STROKE as f32,
        y + STROKE as f32,
        w - 2. * STROKE as f32,
        h - 2. * STROKE as f32,
        (CONTROL_RADIUS - STROKE) as f32,
        control_fill(t, id),
    );
}
unsafe fn control_box(g: P, t: FluentTheme, id: i32, b: DipRect) {
    control(g, t, id, b.x as f32, b.y as f32, b.w as f32, b.h as f32);
}
unsafe fn outline_box(g: P, pen: P, b: DipRect, r: i32) {
    drawing_outline(
        g, pen, b.x as f32, b.y as f32, b.w as f32, b.h as f32, r as f32,
    );
}
unsafe fn component_heading(g: P, f: P, b: DipRect, label: &str, t: FluentTheme) {
    heading(
        g,
        f,
        (b.x + CARD_PADDING) as f32,
        (b.y + S12) as f32,
        label,
        HEADING_SIZE,
        t.text,
    );
}
unsafe fn component_body(g: P, f: P, b: DipRect, label: &str, t: FluentTheme) {
    text(
        g,
        f,
        (b.x + CARD_PADDING) as f32,
        (b.y + S12 + S24) as f32,
        label,
        BODY_SIZE,
        t.secondary,
    );
}
// Dimensional Fabrication: a 96-DPI drawing in the same client coordinate
// space as the real settings renderer. Measurements are UI DIPs, not
// hardware dimensions. The native overlay radius remains a pixel setting.
const DRAWING_INK: u32 = 0x8ec7df;
const DRAWING_DETAIL: u32 = 0x537c92;
const DRAWING_GRID: u32 = 0x203542;

thread_local! {
    static DRAWING_TRACE: Cell<f32> = const { Cell::new(1.0) };
    static DRAWING_FORWARD_EXIT: Cell<bool> = const { Cell::new(false) };
}
// In the ordinary theme transition the pen advances, then its tail
// follows in the same direction. The exit order matches the entry order.
// Complete the strokes before the final material fade.
pub(super) fn stroke_stage(trace: f32, start: f32, end: f32, forward_exit: bool) -> f32 {
    if forward_exit {
        1.0 - smooth_glow((1.0 - trace - start * 0.78) / ((end - start) * 0.78))
    } else {
        smooth_glow((trace - start) / (end - start))
    }
}
fn trace_stage(start: f32, end: f32) -> f32 {
    stroke_stage(
        DRAWING_TRACE.with(Cell::get),
        start,
        end,
        DRAWING_FORWARD_EXIT.with(Cell::get),
    )
}
pub(super) fn stroke_range(t: f32, forward_exit: bool) -> (f32, f32) {
    let t = t.clamp(0., 1.);
    if forward_exit {
        (1. - t, 1.)
    } else {
        (0., t)
    }
}
unsafe fn trace_line(g: P, pen: P, x: f32, y: f32, a: f32, b: f32, t: f32) {
    if t <= 0.0 {
        return;
    }
    let (lo, hi) = stroke_range(t, DRAWING_FORWARD_EXIT.with(Cell::get));
    GdipDrawLine(
        g,
        pen,
        x + (a - x) * lo,
        y + (b - y) * lo,
        x + (a - x) * hi,
        y + (b - y) * hi,
    );
}
// Intersect one segment with the visible interval of the full perimeter.
// Both the head and the tail move clockwise, including the rounded arcs.
pub(super) fn segment_range(lo: f32, hi: f32, offset: f32, length: f32) -> (f32, f32) {
    if length <= 0.0 {
        return (0., 0.);
    }
    (
        ((lo - offset) / length).clamp(0., 1.),
        ((hi - offset) / length).clamp(0., 1.),
    )
}
unsafe fn drawing_outline(g: P, pen: P, x: f32, y: f32, w: f32, h: f32, r: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let lag = (x / SETTINGS_WIDTH as f32 + y / SETTINGS_HEIGHT as f32).clamp(0., 2.) * 0.055;
    let t = trace_stage(0.12 + lag, 0.69 + lag);
    if t <= 0.0 {
        return;
    }
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let horiz = w - 2. * r;
    let vert = h - 2. * r;
    let arc = std::f32::consts::FRAC_PI_2 * r;
    let total = 2. * (horiz + vert) + 4. * arc;
    let (head, tail) = stroke_range(t, DRAWING_FORWARD_EXIT.with(Cell::get));
    let (lo, hi) = (head * total, tail * total);
    let mut offset = 0.;
    for (x1, y1, x2, y2, cx, cy, angle, length) in [
        (x + r, y, x + w - r, y, x + w - 2. * r, y, -90., horiz),
        (
            x + w,
            y + r,
            x + w,
            y + h - r,
            x + w - 2. * r,
            y + h - 2. * r,
            0.,
            vert,
        ),
        (
            x + w - r,
            y + h,
            x + r,
            y + h,
            x,
            y + h - 2. * r,
            90.,
            horiz,
        ),
        (x, y + h - r, x, y + r, x, y, 180., vert),
    ] {
        let (a, b) = segment_range(lo, hi, offset, length);
        if b > a {
            GdipDrawLine(
                g,
                pen,
                x1 + (x2 - x1) * a,
                y1 + (y2 - y1) * a,
                x1 + (x2 - x1) * b,
                y1 + (y2 - y1) * b,
            );
        }
        offset += length;
        if offset >= hi {
            break;
        }
        let (a, b) = segment_range(lo, hi, offset, arc);
        if b > a {
            GdipDrawArc(
                g,
                pen,
                cx,
                cy,
                2. * r,
                2. * r,
                angle + 90. * a,
                90. * (b - a),
            );
        }
        offset += arc;
        if offset >= hi {
            break;
        }
    }
}
unsafe fn drawing_line(g: P, pen: P, x: f32, y: f32, a: f32, b: f32) {
    trace_line(g, pen, x, y, a, b, trace_stage(0.25, 0.73));
}
unsafe fn dimension_line(g: P, pen: P, x: f32, y: f32, a: f32, b: f32, step: u8) {
    let t = match step {
        0 => trace_stage(0.45, 0.64),
        1 => trace_stage(0.55, 0.79),
        _ => trace_stage(0.72, 0.86),
    };
    trace_line(g, pen, x, y, a, b, t);
}
// Labels use a small set of repeated sizes and a single ink color.
// Reuse GDI+ fonts and brushes within the drawing instead of creating
// and deleting dozens of objects for each animation frame.
#[derive(Default)]
struct DrawingTextCache {
    fonts: Vec<(u32, P)>,
    brushes: Vec<(u32, P)>,
}
impl Drop for DrawingTextCache {
    fn drop(&mut self) {
        unsafe {
            for (_, font) in self.fonts.drain(..) {
                GdipDeleteFont(font);
            }
            for (_, brush) in self.brushes.drain(..) {
                GdipDeleteBrush(brush);
            }
        }
    }
}
thread_local! {
    static DRAWING_TEXT: RefCell<Option<DrawingTextCache>> = const { RefCell::new(None) };
}
unsafe fn drawing_label(g: P, f: P, x: f32, y: f32, label: &str, size: f32, color: u32) {
    let lag = (y / SETTINGS_HEIGHT as f32).clamp(0., 1.) * 0.08;
    let t = trace_stage(0.64 + lag, 0.91 + lag);
    let count = (label.chars().count() as f32 * t).floor() as usize;
    if count == 0 {
        return;
    }
    let end = label
        .char_indices()
        .nth(count)
        .map(|(i, _)| i)
        .unwrap_or(label.len());
    let forward_exit = DRAWING_FORWARD_EXIT.with(Cell::get);
    DRAWING_TEXT.with(|cell| {
        let mut cache = cell.borrow_mut();
        let Some(cache) = cache.as_mut() else {
            return;
        };
        let key = size.to_bits();
        let font = if let Some(&(_, font)) = cache.fonts.iter().find(|(k, _)| *k == key) {
            font
        } else {
            let mut font = ptr::null_mut();
            if GdipCreateFont(f, size, 0, 2, &mut font) != 0 {
                return;
            }
            cache.fonts.push((key, font));
            font
        };
        let brush = if let Some(&(_, brush)) = cache.brushes.iter().find(|(k, _)| *k == color) {
            brush
        } else {
            let mut brush = ptr::null_mut();
            if GdipCreateSolidFill(0xff000000 | color, &mut brush) != 0 {
                return;
            }
            cache.brushes.push((color, brush));
            brush
        };
        let layout = R {
            x,
            y,
            w: 400.,
            h: 32.,
        };
        if forward_exit && count < label.chars().count() {
            let full = wide(label);
            let mut bounds = R {
                x: 0.,
                y: 0.,
                w: 0.,
                h: 0.,
            };
            let mut saved = 0u32;
            if GdipMeasureString(
                g,
                full.as_ptr(),
                (full.len() - 1) as i32,
                font,
                &layout,
                ptr::null_mut(),
                &mut bounds,
                ptr::null_mut(),
                ptr::null_mut(),
            ) == 0
                && bounds.w > 0.0
                && GdipSaveGraphics(g, &mut saved) == 0
            {
                // Keep the label stationary; erase it left-to-right.
                let left = bounds.x + bounds.w * (1. - t);
                if GdipSetClipRect(
                    g,
                    left,
                    y - 2.,
                    (bounds.x + bounds.w - left + 2.).max(0.),
                    36.,
                    1,
                ) == 0
                {
                    GdipDrawString(
                        g,
                        full.as_ptr(),
                        (full.len() - 1) as i32,
                        font,
                        &layout,
                        ptr::null_mut(),
                        brush,
                    );
                }
                GdipRestoreGraphics(g, saved);
            } else {
                // A leading-space fallback retains the monospace layout.
                let skip = label.chars().count() - count;
                let start = label
                    .char_indices()
                    .nth(skip)
                    .map(|(i, _)| i)
                    .unwrap_or(label.len());
                let suffix = wide(&format!("{}{}", " ".repeat(skip), &label[start..]));
                GdipDrawString(
                    g,
                    suffix.as_ptr(),
                    (suffix.len() - 1) as i32,
                    font,
                    &layout,
                    ptr::null_mut(),
                    brush,
                );
            }
        } else {
            let label = wide(&label[..end]);
            GdipDrawString(
                g,
                label.as_ptr(),
                (label.len() - 1) as i32,
                font,
                &layout,
                ptr::null_mut(),
                brush,
            );
        }
    });
}
unsafe fn dim_h(g: P, f: P, pen: P, a: f32, b: f32, y: f32, offset: f32, label: &str) {
    let yy = y + offset;
    dimension_line(g, pen, a, y, a, yy, 0);
    dimension_line(g, pen, b, y, b, yy, 0);
    dimension_line(g, pen, a, yy, b, yy, 1);
    for x in [a, b] {
        dimension_line(g, pen, x - 2., yy + 3., x + 2., yy - 3., 2);
    }
    drawing_label(
        g,
        f,
        (a + b) / 2. - (label.chars().count() as f32 * 2.7),
        yy - 14.,
        label,
        10.,
        DRAWING_INK,
    );
}
unsafe fn dim_v(g: P, f: P, pen: P, a: f32, b: f32, x: f32, offset: f32, label: &str) {
    let xx = x + offset;
    dimension_line(g, pen, x, a, xx, a, 0);
    dimension_line(g, pen, x, b, xx, b, 0);
    dimension_line(g, pen, xx, a, xx, b, 1);
    for y in [a, b] {
        dimension_line(g, pen, xx - 3., y + 2., xx + 3., y - 2., 2);
    }
    // Keep the horizontal dimension label inside the shared outer margin.
    drawing_label(g, f, xx + 2., (a + b) / 2. - 6., label, 8., DRAWING_INK);
}
unsafe fn leader(g: P, f: P, pen: P, x: f32, y: f32, a: f32, b: f32, label: &str) {
    dimension_line(g, pen, x, y, a, b, 0);
    dimension_line(g, pen, a, b, a + 10., b, 1);
    drawing_label(g, f, a + 12., b - 7., label, 10., DRAWING_INK);
}

pub(super) unsafe fn draw_blueprint(
    bits: *mut u8,
    width: i32,
    height: i32,
    dpi: u32,
    radius: f32,
    trace: f32,
    interactive: bool,
    solid: bool,
    forward_exit: bool,
) -> bool {
    let Some(_gdi) = GdiLease::acquire() else {
        return false;
    };
    let mut image = ptr::null_mut();
    let mut g = ptr::null_mut();
    let mut f = ptr::null_mut();
    let mut ink = ptr::null_mut();
    let mut grid = ptr::null_mut();
    let mut detail = ptr::null_mut();
    let ok = GdipCreateBitmapFromScan0(width, height, width * 4, 0x000e200b, bits, &mut image) == 0
        && GdipGetImageGraphicsContext(image, &mut g) == 0
        && (GdipCreateFontFamilyFromName(wide("Consolas").as_ptr(), ptr::null_mut(), &mut f) == 0
            || GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), ptr::null_mut(), &mut f)
                == 0)
        && GdipCreatePen1(0xff000000 | DRAWING_INK, 0.8, 2, &mut ink) == 0
        && GdipCreatePen1(0xff000000 | DRAWING_GRID, 0.5, 2, &mut grid) == 0
        && GdipCreatePen1(0xff000000 | DRAWING_DETAIL, 0.65, 2, &mut detail) == 0;
    if ok {
        GdipSetSmoothingMode(g, 4);
        GdipSetTextRenderingHint(g, 4);
        GdipGraphicsClear(g, if solid { 0xff14232d } else { 0x00000000 });
        DRAWING_TRACE.with(|t| t.set(trace));
        DRAWING_FORWARD_EXIT.with(|v| v.set(forward_exit));
        DRAWING_TEXT.with(|cache| *cache.borrow_mut() = Some(DrawingTextCache::default()));
        GdipSetPageUnit(g, 2);
        GdipScaleWorldTransform(g, dpi as f32 / 96., dpi as f32 / 96., 0);
        for x in (0..=SETTINGS_WIDTH).step_by(16) {
            trace_line(
                g,
                grid,
                x as f32,
                0.,
                x as f32,
                SETTINGS_HEIGHT as f32,
                trace_stage(0.01, 0.42),
            );
        }
        for y in (0..=SETTINGS_HEIGHT).step_by(16) {
            trace_line(
                g,
                grid,
                0.,
                y as f32,
                SETTINGS_WIDTH as f32,
                y as f32,
                trace_stage(0.05, 0.46),
            );
        }
        drawing_outline(
            g,
            ink,
            1.,
            1.,
            SETTINGS_WIDTH as f32 - 2.,
            SETTINGS_HEIGHT as f32 - 2.,
            0.,
        );
        drawing_label(
            g,
            f,
            MARGIN as f32,
            TITLE_Y as f32,
            "Arco",
            TITLE_SIZE,
            DRAWING_INK,
        );
        drawing_label(g, f, 120., 15., "DIMENSIONAL FABRICATION", 13., DRAWING_INK);
        drawing_label(
            g,
            f,
            120.,
            32.,
            &format!(
                "{} DIP STROKE / R{} CARDS / {} DIP GAP / {} DIP INSET",
                STROKE, CARD_RADIUS, COLUMN_GAP, CARD_PADDING
            ),
            9.,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            650.,
            12.,
            &format!("{} x {} DIP / 96 DPI REF", SETTINGS_WIDTH, SETTINGS_HEIGHT),
            11.,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            MARGIN as f32,
            SECTION_Y as f32,
            DISPLAY_LABEL,
            SECTION_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            CONTROL_X as f32,
            SECTION_Y as f32,
            APPEARANCE_LABEL,
            SECTION_SIZE,
            DRAWING_INK,
        );

        // The schematic and normal renderer consume the same rectangles.
        for b in CARDS {
            outline_box(g, ink, b, CARD_RADIUS);
            outline_box(g, detail, b.inset(STROKE), CARD_RADIUS - STROKE);
        }
        for b in [DISPLAY_CARD, POWER_CARD] {
            dim_h(
                g,
                f,
                detail,
                b.x as f32,
                b.right() as f32,
                b.y as f32,
                -7.,
                &b.w.to_string(),
            );
        }
        dim_v(
            g,
            f,
            detail,
            DISPLAY_CARD.y as f32,
            DISPLAY_CARD.bottom() as f32,
            DISPLAY_CARD.x as f32,
            -15.,
            &DISPLAY_CARD.h.to_string(),
        );
        for b in [POWER_CARD, RADIUS_CARD, AMBIENT_CARD, RESET_CARD] {
            dim_v(
                g,
                f,
                detail,
                b.y as f32,
                b.bottom() as f32,
                b.right() as f32,
                4.,
                &b.h.to_string(),
            );
        }
        outline_box(g, ink, SELECTOR, CONTROL_RADIUS);
        let caption = display_selector_text();
        drawing_label(
            g,
            f,
            (SELECTOR.x + 10) as f32,
            (SELECTOR.y + 8) as f32,
            &caption,
            BODY_SIZE,
            DRAWING_INK,
        );
        let arrow_x = (SELECTOR.right() - 16) as f32;
        let arrow_y = (SELECTOR.y + 14) as f32;
        drawing_line(g, ink, arrow_x - 5., arrow_y, arrow_x, arrow_y + 5.);
        drawing_line(g, ink, arrow_x, arrow_y + 5., arrow_x + 5., arrow_y);
        // Put the selector dimensions in the gap above the monitor body,
        // leaving the real selector caption unobstructed.
        drawing_label(
            g,
            f,
            (SELECTOR.x + 10) as f32,
            (SELECTOR.bottom() + 2) as f32,
            &format!(
                "SELECTOR {} x {} / R{}",
                SELECTOR.w, SELECTOR.h, CONTROL_RADIUS
            ),
            9.,
            DRAWING_INK,
        );
        outline_box(g, ink, BODY, BODY_RADIUS);
        outline_box(g, detail, BODY.inset(STROKE), BODY_RADIUS - STROKE);
        outline_box(g, ink, SCREEN, 1);
        let r = radius.max(0.).min(35.);
        drawing_outline(
            g,
            ink,
            SCREEN_X,
            SCREEN_Y,
            SCREEN_W,
            SCREEN_H,
            r.max(SCREEN_MIN_RADIUS),
        );
        // Reference axes and corner radius leader.
        let cx = SCREEN_X + SCREEN_W / 2.;
        let cy = SCREEN_Y + SCREEN_H / 2.;
        drawing_line(g, detail, cx, SCREEN_Y, cx, SCREEN_Y + SCREEN_H);
        drawing_line(g, detail, SCREEN_X, cy, SCREEN_X + SCREEN_W, cy);
        let inset = ambient_center(r);
        let guide = guide_opacity();
        let drawn_radius = r.max(SCREEN_MIN_RADIUS);
        let anchor = drawn_radius * (1. - std::f32::consts::FRAC_1_SQRT_2);
        if guide < 1. / 255. {
            leader(
                g,
                f,
                detail,
                SCREEN_X + anchor,
                SCREEN_Y + anchor,
                96.,
                164.,
                &format!("SCREEN R{:.1}", drawn_radius),
            );
            leader(
                g,
                f,
                detail,
                BODY.x as f32,
                BODY.y as f32,
                (BODY.x + 22) as f32,
                (BODY.y + 15) as f32,
                &format!("BODY R{} / BEZEL {}", BODY_RADIUS, BEZEL),
            );
        }
        drawing_label(
            g,
            f,
            cx - 90.,
            cy - 17.5,
            "ACTIVE AREA",
            CAPTION_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            cx - 90.,
            cy + 0.5,
            &format!("{} x {}", SCREEN.w, SCREEN.h),
            15.,
            DRAWING_INK,
        );
        if guide >= 1. / 255. {
            let dot = inset.min(3.) * guide;
            for (i, (x, y)) in [
                (SCREEN_X + inset, SCREEN_Y + inset),
                (SCREEN_X + SCREEN_W - inset, SCREEN_Y + inset),
                (SCREEN_X + inset, SCREEN_Y + SCREEN_H - inset),
                (SCREEN_X + SCREEN_W - inset, SCREEN_Y + SCREEN_H - inset),
            ]
            .into_iter()
            .enumerate()
            {
                if dot > 0. {
                    drawing_outline(g, ink, x - dot, y - dot, dot * 2., dot * 2., dot);
                }
                let label = GUIDE_LABELS[i];
                // The schematic uses monospaced annotation text. Keep its
                // guide anchors inside the same screen areas as the UI.
                let lx = if i % 2 == 0 {
                    SCREEN_X + 25.
                } else {
                    SCREEN_X + SCREEN_W - 25. - label.chars().count() as f32 * 6.6
                };
                let ly = if i < 2 {
                    SCREEN_Y + 22.
                } else {
                    SCREEN_Y + SCREEN_H - 42.
                };
                drawing_label(g, f, lx, ly, label, 11., DRAWING_INK);
            }
            drawing_label(
                g,
                f,
                SCREEN_X + 13.,
                SCREEN_Y + SCREEN_H - 20.,
                &format!("DOT DIA {:.1} / INSET {:.2}", 2. * dot, inset),
                9.,
                DRAWING_INK,
            );
        }
        outline_box(g, ink, STEM, STAND_RADIUS);
        outline_box(g, ink, STAND, STAND_RADIUS);
        dim_h(
            g,
            f,
            detail,
            STAND.x as f32,
            STAND.right() as f32,
            STAND.bottom() as f32,
            9.,
            &STAND.w.to_string(),
        );
        drawing_label(
            g,
            f,
            (STEM.right() + 15) as f32,
            (STEM.y + 9) as f32,
            &format!("STEM {} x {}", STEM.w, STEM.h),
            10.,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            (DISPLAY_CARD.cx() - 81) as f32,
            (STAND.bottom() + 20) as f32,
            PREVIEW_LABEL,
            CAPTION_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            BODY.x as f32,
            (STAND.bottom() + 38) as f32,
            &format!(
                "SCREEN {}x{} R{:.1} / BODY {}x{} R{} / BEZEL {}",
                SCREEN.w, SCREEN.h, drawn_radius, BODY.w, BODY.h, BODY_RADIUS, BEZEL
            ),
            9.,
            DRAWING_INK,
        );
        let left = PANEL_X as f32;
        let right = SLIDER_END as f32;
        let track = TRACK_Y as f32;
        drawing_label(
            g,
            f,
            left,
            (POWER_CARD.y + S12) as f32,
            POWER_LABEL,
            HEADING_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            left,
            (POWER_CARD.y + S12 + S24) as f32,
            POWER_DESCRIPTION,
            BODY_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            left,
            (RADIUS_CARD.y + S12) as f32,
            RADIUS_LABEL,
            HEADING_SIZE,
            DRAWING_INK,
        );
        outline_box(g, ink, VALUE_FIELD, CONTROL_RADIUS);
        let value = SLIDER_RADIUS.with(Cell::get);
        drawing_label(
            g,
            f,
            (VALUE_FIELD.x + S8) as f32,
            (VALUE_FIELD.y + 5) as f32,
            &radius_value_text(),
            BODY_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            left,
            (RADIUS_CARD.y + S12 + S24) as f32,
            RADIUS_DESCRIPTION,
            BODY_SIZE,
            DRAWING_INK,
        );
        let zone = slider_position(AMBIENT_MIN_RADIUS);
        let pos = slider_position(value);
        drawing_outline(
            g,
            detail,
            zone,
            track - ZONE_OUTSET as f32,
            right - zone,
            ZONE_H as f32,
            ZONE_RADIUS as f32,
        );
        drawing_outline(
            g,
            ink,
            left,
            track,
            SLIDER_WIDTH as f32,
            TRACK_H as f32,
            TRACK_H as f32 / 2.,
        );
        if pos > left {
            trace_line(
                g,
                ink,
                left,
                track + TRACK_H as f32 / 2.,
                pos,
                track + TRACK_H as f32 / 2.,
                trace_stage(0.25, 0.73),
            );
        }
        for i in 0..=7 {
            let x = slider_position(i as f32 * 5.);
            let y = track + TICK_OFFSET as f32;
            drawing_line(
                g,
                detail,
                x,
                y,
                x,
                y + if i == 5 {
                    TICK_LONG as f32
                } else {
                    TICK_SHORT as f32
                },
            );
        }
        let inner_dia = thumb_core(DRAG.with(Cell::get), HOVER.with(Cell::get) == 6);
        for dia in [THUMB_DIA as f32, THUMB_INNER as f32, inner_dia] {
            drawing_outline(
                g,
                ink,
                pos - dia / 2.,
                track + TRACK_H as f32 / 2. - dia / 2.,
                dia,
                dia,
                dia / 2.,
            );
        }
        drawing_label(
            g,
            f,
            zone - 32.,
            track - 23.,
            "Ambient zone",
            11.,
            DRAWING_INK,
        );
        drawing_label(g, f, left, 263., "0 px", CAPTION_SIZE, DRAWING_INK);
        drawing_label(g, f, zone - 32., 278., "25 px · Default", 11., DRAWING_INK);
        drawing_label(g, f, right - 34., 263., "35 px", CAPTION_SIZE, DRAWING_INK);
        // Place the track measurement below the value labels and retain
        // the thumb specification in otherwise unused space.
        dim_h(
            g,
            f,
            detail,
            left,
            right,
            track + 38.,
            8.,
            &SLIDER_WIDTH.to_string(),
        );
        drawing_label(
            g,
            f,
            left,
            track + 33.,
            &format!(
                "TRACK {} / THUMB DIA {},{},{:.0}",
                TRACK_H, THUMB_DIA, THUMB_INNER, inner_dia
            ),
            9.,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            left,
            (AMBIENT_CARD.y + S12) as f32,
            AMBIENT_LABEL,
            HEADING_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            left,
            (AMBIENT_CARD.y + S12 + S24) as f32,
            AMBIENT_DESCRIPTION,
            BODY_SIZE,
            DRAWING_INK,
        );
        for (id, b, active) in [
            (3, POWER_CARD, ENABLED.with(Cell::get)),
            (12, AMBIENT_CARD, AMBIENT_ENABLED.with(Cell::get)),
        ] {
            let sw = switch_box(b);
            outline_box(g, ink, sw, SWITCH_H / 2);
            if !active {
                outline_box(g, detail, sw.inset(STROKE), SWITCH_H / 2 - STROKE);
            }
            outline_box(
                g,
                if active { ink } else { detail },
                switch_knob(sw, active),
                SWITCH_KNOB / 2,
            );
            let label = format!("{} / {}x{}", if active { "ON" } else { "OFF" }, sw.w, sw.h);
            drawing_label(
                g,
                f,
                (sw.right() - 90) as f32,
                (sw.bottom() + 3) as f32,
                &label,
                9.,
                DRAWING_INK,
            );
            if interactive
                && (HOVER.with(Cell::get) == id || PRESSED.with(Cell::get) == id)
                && trace > 0.65
            {
                outline_box(g, detail, sw.inset(-2), SWITCH_H / 2 + 2);
            }
        }
        outline_box(g, ink, RESET_BUTTON, CONTROL_RADIUS);
        let icon_trace = trace_stage(0.25, 0.73);
        let (lo, hi) = stroke_range(icon_trace, forward_exit);
        if hi > lo {
            GdipDrawArc(
                g,
                ink,
                (RESET_BUTTON.x + RESET_ICON_X) as f32,
                (RESET_BUTTON.y + RESET_ICON_Y) as f32,
                RESET_ICON_DIA,
                RESET_ICON_DIA,
                RESET_ICON_START + RESET_ICON_SWEEP * lo,
                RESET_ICON_SWEEP * (hi - lo),
            );
        }
        for (x, y, a, b) in reset_arrow_lines() {
            drawing_line(g, ink, x, y, a, b);
        }
        drawing_label(
            g,
            f,
            (RESET_BUTTON.x + RESET_TEXT_X) as f32,
            (RESET_BUTTON.y + RESET_TEXT_Y) as f32,
            RESET_LABEL,
            BODY_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            (RESET_BUTTON.right() + S16) as f32,
            (RESET_BUTTON.y + 8) as f32,
            &format!(
                "{} x {} / R{}",
                RESET_BUTTON.w, RESET_BUTTON.h, CONTROL_RADIUS
            ),
            10.,
            DRAWING_INK,
        );
        dim_h(
            g,
            f,
            detail,
            DISPLAY_CARD.right() as f32,
            CONTROL_X as f32,
            DISPLAY_CARD.bottom() as f32,
            10.,
            &COLUMN_GAP.to_string(),
        );
        drawing_line(
            g,
            ink,
            MARGIN as f32,
            FOOTER_Y as f32,
            POWER_CARD.right() as f32,
            FOOTER_Y as f32,
        );
        let enabled = ENABLED.with(Cell::get);
        drawing_label(
            g,
            f,
            MARGIN as f32,
            FOOTER_TEXT_Y as f32,
            APP_VERSION,
            CAPTION_SIZE,
            DRAWING_INK,
        );
        drawing_outline(
            g,
            if enabled { ink } else { detail },
            190.,
            (FOOTER_TEXT_Y + 6) as f32,
            7.,
            7.,
            3.5,
        );
        drawing_label(
            g,
            f,
            202.,
            FOOTER_TEXT_Y as f32,
            settings_status_text(enabled),
            CAPTION_SIZE,
            DRAWING_INK,
        );
        drawing_label(
            g,
            f,
            (POWER_CARD.right() - 162) as f32,
            FOOTER_TEXT_Y as f32,
            settings_close_text(),
            CAPTION_SIZE,
            DRAWING_INK,
        );
    }
    DRAWING_TEXT.with(|cache| {
        cache.borrow_mut().take();
    });
    if !detail.is_null() {
        GdipDeletePen(detail);
    }
    if !grid.is_null() {
        GdipDeletePen(grid);
    }
    if !ink.is_null() {
        GdipDeletePen(ink);
    }
    if !f.is_null() {
        GdipDeleteFontFamily(f);
    }
    if !g.is_null() {
        GdipDeleteGraphics(g);
    }
    if !image.is_null() {
        GdipDisposeImage(image);
    }
    ok
}

pub(super) unsafe fn draw(
    bits: *mut u8,
    width: i32,
    height: i32,
    dpi: u32,
    t: FluentTheme,
    mica: bool,
) -> bool {
    let Some(_gdi) = GdiLease::acquire() else {
        return false;
    };
    let mut g = ptr::null_mut();
    let mut f = ptr::null_mut();
    let mut image = ptr::null_mut();
    let ok = GdipCreateBitmapFromScan0(width, height, width * 4, 0x000e200b, bits, &mut image) == 0
        && GdipGetImageGraphicsContext(image, &mut g) == 0
        && (GdipCreateFontFamilyFromName(
            wide("Segoe UI Variable Text").as_ptr(),
            ptr::null_mut(),
            &mut f,
        ) == 0
            || GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), ptr::null_mut(), &mut f)
                == 0);
    if ok {
        GdipSetSmoothingMode(g, 4);
        GdipSetTextRenderingHint(g, 4);
        GdipGraphicsClear(g, if mica { 0 } else { 0xff000000 | t.base });
        GdipSetPageUnit(g, 2);
        GdipScaleWorldTransform(g, dpi as f32 / 96., dpi as f32 / 96., 0);
        GdipSetInterpolationMode(g, 7);
        let en = ENABLED.with(Cell::get);
        heading(
            g,
            f,
            MARGIN as f32,
            TITLE_Y as f32,
            "Arco",
            TITLE_SIZE,
            t.text,
        );
        text(
            g,
            f,
            MARGIN as f32,
            SECTION_Y as f32,
            DISPLAY_LABEL,
            SECTION_SIZE,
            t.secondary,
        );
        text(
            g,
            f,
            CONTROL_X as f32,
            SECTION_Y as f32,
            APPEARANCE_LABEL,
            SECTION_SIZE,
            t.secondary,
        );
        for b in CARDS {
            card(g, t, mica, b.x as f32, b.y as f32, b.w as f32, b.h as f32);
        }
        control_box(g, t, 13, SELECTOR);
        let caption = display_selector_text();
        text(
            g,
            f,
            (SELECTOR.x + 10) as f32,
            (SELECTOR.y + 8) as f32,
            &caption,
            BODY_SIZE,
            t.text,
        );
        let arrow_x = (SELECTOR.right() - 16) as f32;
        let arrow_y = (SELECTOR.y + 14) as f32;
        line(g, t.secondary, arrow_x - 5., arrow_y, arrow_x, arrow_y + 5.);
        line(g, t.secondary, arrow_x, arrow_y + 5., arrow_x + 5., arrow_y);

        monitor_chassis(g, t);
        // Keep the screen inside the bezel at every simulated radius.
        // Vector preview: no per-pixel gradient or bitmap allocation on drag.
        let rad = if GLIDE_LAST.with(Cell::get).is_some() {
            SLIDER_RADIUS.with(Cell::get)
        } else {
            DISPLAY_RADIUS.with(Cell::get)
        };
        rect(
            g,
            SCREEN_X,
            SCREEN_Y,
            SCREEN_W,
            SCREEN_H,
            SCREEN_MIN_RADIUS,
            0x08090a,
        );
        rect(
            g,
            SCREEN_X,
            SCREEN_Y,
            SCREEN_W,
            SCREEN_H,
            rad.max(SCREEN_MIN_RADIUS),
            if t.dark { 0x20344f } else { 0xc9deef },
        );
        let names = GUIDE_LABELS;
        let colors = [0xffad42, 0x42d98a, 0xff5252, 0x528eff];
        let opacity = guide_opacity();
        if opacity >= 1. / 255. {
            let c = ambient_center(rad);
            for i in 0..4 {
                let x = if i % 2 == 0 {
                    SCREEN_X + c
                } else {
                    SCREEN_X + SCREEN_W - c
                };
                let y = if i < 2 {
                    SCREEN_Y + c
                } else {
                    SCREEN_Y + SCREEN_H - c
                };
                let ink = if t.dark { 0xf5f5f5 } else { 0x20344f };

                let d = ambient_center(rad).min(3.) * opacity;
                if d > 0. {
                    rect(
                        g,
                        x - d,
                        y - d,
                        d * 2.,
                        d * 2.,
                        d,
                        mix_color(0x050505, colors[i], opacity),
                    );
                }
                corner_label(g, f, i, names[i], ((opacity * 255.) as u32) << 24 | ink);
            }
        }
        let left = PANEL_X as f32;
        let right = SLIDER_END as f32;
        let track = TRACK_Y as f32;
        let position = slider_position(SLIDER_RADIUS.with(Cell::get));
        text(
            g,
            f,
            (DISPLAY_CARD.cx() - 81) as f32,
            (STAND.bottom() + 20) as f32,
            PREVIEW_LABEL,
            CAPTION_SIZE,
            t.secondary,
        );
        component_heading(g, f, POWER_CARD, POWER_LABEL, t);
        component_body(g, f, POWER_CARD, POWER_DESCRIPTION, t);
        component_heading(g, f, RADIUS_CARD, RADIUS_LABEL, t);
        component_body(g, f, RADIUS_CARD, RADIUS_DESCRIPTION, t);
        control_box(g, t, -1, VALUE_FIELD);
        heading(
            g,
            f,
            (VALUE_FIELD.x + S8) as f32,
            (VALUE_FIELD.y + 5) as f32,
            &radius_value_text(),
            BODY_SIZE,
            t.text,
        );
        let zone = slider_position(AMBIENT_MIN_RADIUS);
        rect(
            g,
            zone,
            track - ZONE_OUTSET as f32,
            right - zone,
            ZONE_H as f32,
            ZONE_RADIUS as f32,
            t.zone,
        );
        rect(
            g,
            left,
            track,
            SLIDER_WIDTH as f32,
            TRACK_H as f32,
            TRACK_H as f32 / 2.,
            t.track,
        );
        if position > left {
            rect(
                g,
                left,
                track,
                position - left,
                TRACK_H as f32,
                TRACK_H as f32 / 2.,
                t.accent,
            );
        }
        for i in 0..=7 {
            let x = slider_position(i as f32 * 5.0);
            rect(
                g,
                x,
                track + TICK_OFFSET as f32,
                STROKE as f32,
                if i == 5 {
                    TICK_LONG as f32
                } else {
                    TICK_SHORT as f32
                },
                0.,
                if i == 5 { t.accent } else { t.track },
            );
        }
        text(
            g,
            f,
            zone - 32.,
            track - 23.,
            "Ambient zone",
            11.,
            t.secondary,
        );
        let cy = track + TRACK_H as f32 / 2.;
        let inner = thumb_core(DRAG.with(Cell::get), HOVER.with(Cell::get) == 6);
        for (dia, color) in [
            (THUMB_DIA as f32, t.stroke),
            (THUMB_INNER as f32, t.thumb),
            (inner, t.accent),
        ] {
            rect(
                g,
                position - dia / 2.,
                cy - dia / 2.,
                dia,
                dia,
                dia / 2.,
                color,
            );
        }
        text(g, f, left, 263., "0 px", 12., t.secondary);
        text(g, f, zone - 32., 278., "25 px · Default", 11., t.secondary);
        text(g, f, right - 34., 263., "35 px", 12., t.secondary);
        component_heading(g, f, AMBIENT_CARD, AMBIENT_LABEL, t);
        component_body(g, f, AMBIENT_CARD, AMBIENT_DESCRIPTION, t);
        for (id, b, active) in [
            (3, POWER_CARD, en),
            (12, AMBIENT_CARD, AMBIENT_ENABLED.with(Cell::get)),
        ] {
            let sw = switch_box(b);
            rect_box(g, sw, SWITCH_H / 2, if active { t.accent } else { t.track });
            if !active {
                rect_box(
                    g,
                    sw.inset(STROKE),
                    SWITCH_H / 2 - STROKE,
                    control_fill(t, id),
                );
            }
            rect_box(
                g,
                switch_knob(sw, active),
                SWITCH_KNOB / 2,
                if active { t.on_accent } else { t.secondary },
            );
        }
        control_box(g, t, 4, RESET_BUTTON);
        // Consistent outline reset glyph, not font-dependent.
        let mut pen = ptr::null_mut();
        if GdipCreatePen1(0xff000000 | t.secondary, 1.5, 2, &mut pen) == 0 {
            GdipDrawArc(
                g,
                pen,
                (RESET_BUTTON.x + RESET_ICON_X) as f32,
                (RESET_BUTTON.y + RESET_ICON_Y) as f32,
                RESET_ICON_DIA,
                RESET_ICON_DIA,
                RESET_ICON_START,
                RESET_ICON_SWEEP,
            );
            GdipDeletePen(pen);
        }
        for (x, y, a, b) in reset_arrow_lines() {
            line(g, t.secondary, x, y, a, b);
        }
        text(
            g,
            f,
            (RESET_BUTTON.x + RESET_TEXT_X) as f32,
            (RESET_BUTTON.y + RESET_TEXT_Y) as f32,
            RESET_LABEL,
            BODY_SIZE,
            t.text,
        );
        rect(
            g,
            MARGIN as f32,
            FOOTER_Y as f32,
            (SETTINGS_WIDTH - 2 * MARGIN) as f32,
            STROKE as f32,
            0.,
            t.stroke,
        );
        text(
            g,
            f,
            MARGIN as f32,
            FOOTER_TEXT_Y as f32,
            APP_VERSION,
            CAPTION_SIZE,
            t.secondary,
        );
        rect(
            g,
            190.,
            (FOOTER_TEXT_Y + 6) as f32,
            7.,
            7.,
            3.5,
            if en { t.accent } else { t.track },
        );
        text(
            g,
            f,
            202.,
            FOOTER_TEXT_Y as f32,
            settings_status_text(en),
            CAPTION_SIZE,
            t.secondary,
        );
        text(
            g,
            f,
            (POWER_CARD.right() - 162) as f32,
            FOOTER_TEXT_Y as f32,
            settings_close_text(),
            CAPTION_SIZE,
            t.secondary,
        );
    }
    if !f.is_null() {
        GdipDeleteFontFamily(f);
    }
    if !g.is_null() {
        GdipDeleteGraphics(g);
    }
    if !image.is_null() {
        GdipDisposeImage(image);
    }
    ok
}
