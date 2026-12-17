//! Minimal GDI+ FFI used for anti-aliased native drawing.
//!
//! `gdiplus.dll` is a normal PE import. The drawing session (including the
//! GDI+ worker) is lazy: it starts on first use and shuts down after the last
//! live guard drops. A background-only controller does not start a session.

use std::sync::Mutex;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::HDC;

type GpStatus = i32;
type GpGraphics = *mut core::ffi::c_void;
type GpPath = *mut core::ffi::c_void;
type GpBrush = *mut core::ffi::c_void;
type GpPen = *mut core::ffi::c_void;

const STATUS_OK: GpStatus = 0;
const SMOOTHING_MODE_ANTI_ALIAS: i32 = 4;
const FILL_MODE_ALTERNATE: i32 = 0;
const UNIT_PIXEL: i32 = 2;

#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_event_callback: *const core::ffi::c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut core::ffi::c_void,
    ) -> GpStatus;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut GpGraphics) -> GpStatus;
    fn GdipDeleteGraphics(graphics: GpGraphics) -> GpStatus;
    fn GdipSetSmoothingMode(graphics: GpGraphics, mode: i32) -> GpStatus;
    fn GdipGraphicsClear(graphics: GpGraphics, color: u32) -> GpStatus;
    fn GdipCreatePath(fill_mode: i32, path: *mut GpPath) -> GpStatus;
    fn GdipDeletePath(path: GpPath) -> GpStatus;
    fn GdipAddPathArc(
        path: GpPath,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        start_angle: f32,
        sweep_angle: f32,
    ) -> GpStatus;
    fn GdipAddPathEllipse(path: GpPath, x: f32, y: f32, width: f32, height: f32) -> GpStatus;
    fn GdipAddPathRectangle(path: GpPath, x: f32, y: f32, width: f32, height: f32) -> GpStatus;
    fn GdipClosePathFigure(path: GpPath) -> GpStatus;
    fn GdipCreateSolidFill(color: u32, brush: *mut GpBrush) -> GpStatus;
    fn GdipDeleteBrush(brush: GpBrush) -> GpStatus;
    fn GdipFillPath(graphics: GpGraphics, brush: GpBrush, path: GpPath) -> GpStatus;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut GpPen) -> GpStatus;
    fn GdipDeletePen(pen: GpPen) -> GpStatus;
    fn GdipDrawPath(graphics: GpGraphics, pen: GpPen, path: GpPath) -> GpStatus;
    fn GdipDrawArc(
        graphics: GpGraphics,
        pen: GpPen,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        start_angle: f32,
        sweep_angle: f32,
    ) -> GpStatus;
}

struct Session {
    token: usize,
    users: usize,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// Keeps one GDI+ session alive while the guard exists. The UI's `Gfx` holds
/// one guard for the lifetime of the visible window; each `Canvas` also holds
/// one so short-lived callers (installer rounded rectangles, tests) are safe.
/// Serialize the last shutdown with acquisition of the next session.
pub struct SessionGuard {
    _private: (),
}

impl SessionGuard {
    pub fn acquire() -> Option<Self> {
        let mut state = match SESSION.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(session) = state.as_mut() {
            session.users += 1;
            return Some(Self { _private: () });
        }
        let token = unsafe {
            let mut token = 0usize;
            let input = GdiplusStartupInput {
                version: 1,
                debug_event_callback: std::ptr::null(),
                // Let GDI+ handle notifications even for offscreen callers
                // without a message loop and windows created mid-loop.
                suppress_background_thread: 0,
                suppress_external_codecs: 1,
            };
            if GdiplusStartup(&mut token, &input, std::ptr::null_mut()) == STATUS_OK && token != 0 {
                token
            } else {
                0
            }
        };
        if token == 0 {
            return None;
        }
        *state = Some(Session { token, users: 1 });
        Some(Self { _private: () })
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let mut state = match SESSION.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(session) = state.as_mut() {
            session.users -= 1;
            if session.users == 0 {
                unsafe { GdiplusShutdown(session.token) };
                *state = None;
            }
        }
    }
}

/// Starts and immediately releases a GDI+ session to probe availability.
pub fn available() -> bool {
    SessionGuard::acquire().is_some()
}

/// COLORREF (`0x00BBGGRR`) -> GDI+ ARGB (`0xAARRGGBB`).
fn argb(color: COLORREF, alpha: u8) -> u32 {
    let c = color.0;
    ((alpha as u32) << 24) | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

struct Path(GpPath);
impl Drop for Path {
    fn drop(&mut self) {
        unsafe {
            let _ = GdipDeletePath(self.0);
        }
    }
}

fn rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    unsafe {
        let mut path: GpPath = std::ptr::null_mut();
        if GdipCreatePath(FILL_MODE_ALTERNATE, &mut path) != STATUS_OK || path.is_null() {
            return None;
        }
        let path = Path(path);
        let d = (radius.max(0.0) * 2.0).min(w).min(h);
        if d < 1.0 {
            let _ = GdipAddPathRectangle(path.0, x, y, w, h);
        } else {
            let _ = GdipAddPathArc(path.0, x, y, d, d, 180.0, 90.0);
            let _ = GdipAddPathArc(path.0, x + w - d, y, d, d, 270.0, 90.0);
            let _ = GdipAddPathArc(path.0, x + w - d, y + h - d, d, d, 0.0, 90.0);
            let _ = GdipAddPathArc(path.0, x, y + h - d, d, d, 90.0, 90.0);
            let _ = GdipClosePathFigure(path.0);
        }
        Some(path)
    }
}

fn ellipse_path(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    unsafe {
        let mut path: GpPath = std::ptr::null_mut();
        if GdipCreatePath(FILL_MODE_ALTERNATE, &mut path) != STATUS_OK || path.is_null() {
            return None;
        }
        let path = Path(path);
        let _ = GdipAddPathEllipse(path.0, x, y, w, h);
        Some(path)
    }
}

/// One GDI+ Graphics bound to a device or memory DC. Create and drop it around
/// a batch of shape drawing; do not issue raw GDI calls while it is alive.
pub struct Canvas {
    graphics: GpGraphics,
    _session: SessionGuard,
}

impl Canvas {
    pub fn new(hdc: HDC) -> Option<Self> {
        let session = SessionGuard::acquire()?;
        unsafe {
            let mut graphics: GpGraphics = std::ptr::null_mut();
            if GdipCreateFromHDC(hdc, &mut graphics) != STATUS_OK || graphics.is_null() {
                return None;
            }
            let _ = GdipSetSmoothingMode(graphics, SMOOTHING_MODE_ANTI_ALIAS);
            Some(Self {
                graphics,
                _session: session,
            })
        }
    }

    pub fn clear(&mut self, color: COLORREF) -> bool {
        unsafe { GdipGraphicsClear(self.graphics, argb(color, 255)) == STATUS_OK }
    }

    fn fill_path(&mut self, path: &Path, color: COLORREF, alpha: u8) -> bool {
        unsafe {
            let mut brush: GpBrush = std::ptr::null_mut();
            if GdipCreateSolidFill(argb(color, alpha), &mut brush) != STATUS_OK || brush.is_null() {
                return false;
            }
            let ok = GdipFillPath(self.graphics, brush, path.0) == STATUS_OK;
            let _ = GdipDeleteBrush(brush);
            ok
        }
    }

    fn stroke_path(&mut self, path: &Path, color: COLORREF, alpha: u8, width: f32) -> bool {
        unsafe {
            let mut pen: GpPen = std::ptr::null_mut();
            if GdipCreatePen1(argb(color, alpha), width.max(0.5), UNIT_PIXEL, &mut pen) != STATUS_OK
                || pen.is_null()
            {
                return false;
            }
            let ok = GdipDrawPath(self.graphics, pen, path.0) == STATUS_OK;
            let _ = GdipDeletePen(pen);
            ok
        }
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: COLORREF) -> bool {
        // Graphics from an HDC samples the upper-left pixel at +0.5. Shift
        // integer-aligned layouts by half a pixel so edges stay crisp.
        let (x, y) = (x - 0.5, y - 0.5);
        if let Some(p) = rect_path(x, y, w, h, 0.0) {
            self.fill_path(&p, color, 255)
        } else {
            false
        }
    }

    pub fn fill_round(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: COLORREF,
    ) -> bool {
        let (x, y) = (x - 0.5, y - 0.5);
        if let Some(p) = rect_path(x, y, w, h, radius) {
            self.fill_path(&p, color, 255)
        } else {
            false
        }
    }

    /// Stroke a rounded rectangle fully inside its bounds.
    pub fn stroke_round(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        width: f32,
        color: COLORREF,
    ) -> bool {
        let inset = width.max(0.5) / 2.0;
        let (x, y) = (x - 0.5, y - 0.5);
        if let Some(p) = rect_path(
            x + inset,
            y + inset,
            w - inset * 2.0,
            h - inset * 2.0,
            (radius - inset).max(0.0),
        ) {
            self.stroke_path(&p, color, 255, width)
        } else {
            false
        }
    }

    pub fn fill_ellipse(&mut self, x: f32, y: f32, w: f32, h: f32, color: COLORREF) -> bool {
        let (x, y) = (x - 0.5, y - 0.5);
        if let Some(p) = ellipse_path(x, y, w, h) {
            self.fill_path(&p, color, 255)
        } else {
            false
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: COLORREF) -> bool {
        self.fill_ellipse(cx - radius, cy - radius, radius * 2.0, radius * 2.0, color)
    }

    /// Draw an elliptical arc (degrees, clockwise from +x because y grows down).
    pub fn draw_arc(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        start: f32,
        sweep: f32,
        width: f32,
        color: COLORREF,
    ) -> bool {
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        let (x, y) = (x - 0.5, y - 0.5);
        unsafe {
            let mut pen: GpPen = std::ptr::null_mut();
            if GdipCreatePen1(argb(color, 255), width.max(0.5), UNIT_PIXEL, &mut pen) != STATUS_OK
                || pen.is_null()
            {
                return false;
            }
            let ok = GdipDrawArc(self.graphics, pen, x, y, w, h, start, sweep) == STATUS_OK;
            let _ = GdipDeletePen(pen);
            ok
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = GdipDeleteGraphics(self.graphics);
        }
    }
}

/// Anti-aliased rounded-rectangle fill with an optional 1px border.
/// Returns `false` when GDI+ is unavailable so the caller can fall back.
pub fn fill_round(
    hdc: HDC,
    r: RECT,
    radius: i32,
    fill: COLORREF,
    border: Option<COLORREF>,
) -> bool {
    let Some(mut canvas) = Canvas::new(hdc) else {
        return false;
    };
    let x = r.left as f32;
    let y = r.top as f32;
    let w = (r.right - r.left) as f32;
    let h = (r.bottom - r.top) as f32;
    let mut result = canvas.fill_round(x, y, w, h, radius as f32, fill);
    if result {
        if let Some(bc) = border {
            result = canvas.stroke_round(x, y, w, h, radius as f32, 1.0, bc);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::*;

    #[test]
    fn concurrent_sessions_can_draw_across_last_release() {
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| unsafe {
                    let dc = CreateCompatibleDC(None);
                    assert!(!dc.0.is_null());
                    for _ in 0..24 {
                        let guard = SessionGuard::acquire().unwrap();
                        let mut canvas = Canvas::new(dc).unwrap();
                        drop(guard);
                        std::thread::yield_now();
                        assert!(canvas.clear(COLORREF(0)));
                        drop(canvas);
                    }
                    let _ = DeleteDC(dc);
                });
            }
        });
        assert!(available());
    }

    #[test]
    fn rounded_corners_are_antialiased() {
        if !available() {
            return;
        }
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, 64, 64);
            let old = SelectObject(mem, HGDIOBJ(bmp.0));
            let white = CreateSolidBrush(COLORREF(0x00FFFFFF));
            let rc = RECT {
                left: 0,
                top: 0,
                right: 64,
                bottom: 64,
            };
            FillRect(mem, &rc, white);
            let _ = DeleteObject(HGDIOBJ(white.0));
            let r = RECT {
                left: 4,
                top: 4,
                right: 60,
                bottom: 60,
            };
            assert!(fill_round(mem, r, 10, COLORREF(0), None));
            let mut has_white = false;
            let mut has_black = false;
            let mut has_midtone = false;
            for y in 0..64 {
                for x in 0..64 {
                    let c = GetPixel(mem, x, y).0;
                    if c == 0x00FFFFFF {
                        has_white = true;
                    } else if c == 0 {
                        has_black = true;
                    } else {
                        has_midtone = true;
                    }
                }
            }
            let _ = SelectObject(mem, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(mem);
            let _ = ReleaseDC(None, screen);
            assert!(has_white && has_black, "fill did not draw expected colors");
            assert!(has_midtone, "no interpolated pixels: anti-aliasing missing");
        }
    }

    #[test]
    fn canvas_shapes_draw_onto_a_dib_section() {
        if !available() {
            return;
        }
        unsafe {
            let bmp = crate::ui::winutil::rasterize_svg(
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="#fff"/></svg>"##,
                40,
            )
            .unwrap();
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, HGDIOBJ(bmp.hbmp.0));
            let mut canvas = Canvas::new(dc).unwrap();
            assert!(canvas.clear(COLORREF(0x00FF0000)));
            assert!(canvas.fill_round(5.0, 5.0, 20.0, 20.0, 6.0, COLORREF(0x0000FF00)));
            assert!(canvas.fill_circle(30.0, 30.0, 6.0, COLORREF(0x000000FF)));
            assert!(canvas.draw_arc(10.0, 10.0, 18.0, 18.0, 0.0, 180.0, 2.0, COLORREF(0)));
            drop(canvas);
            let _ = GdiFlush();
            let bits = std::slice::from_raw_parts(bmp.bits, 40 * 40 * 4);
            let pixel = |x: usize, y: usize| {
                let i = (y * 40 + x) * 4;
                (bits[i], bits[i + 1], bits[i + 2])
            };
            // COLORREF is 0x00BBGGRR; the top-down DIB stores BGRA bytes.
            // Top-left background: COLORREF blue -> B,G,R = 255,0,0.
            assert_eq!(pixel(1, 1), (255, 0, 0));
            // Rounded shape centre: COLORREF green -> B,G,R = 0,255,0.
            assert_eq!(pixel(15, 15), (0, 255, 0));
            // Circle centre: COLORREF red -> B,G,R = 0,0,255.
            assert_eq!(pixel(30, 30), (0, 0, 255));
            let _ = SelectObject(dc, old);
            let _ = DeleteDC(dc);
        }
    }
}
