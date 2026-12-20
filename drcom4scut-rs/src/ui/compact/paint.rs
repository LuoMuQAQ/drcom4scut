//! Palette, logical layout, cached fonts/bitmaps and the event-driven scene
//! painter for the compact Win32 window.

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HFONT, HGDIOBJ,
};

use crate::model::LinkState;
use crate::ui::compact::assets::{self, Icon};
use crate::ui::compact::window::{spinner_patch_rect, Focus, Hit, Ui};
use crate::ui::gdiplus;
use crate::ui::winutil::{self, SvgBmp};

pub mod setup;

pub(super) const WIDTH: f32 = 352.0;
pub(super) const HEIGHT: f32 = 392.0;
pub(super) const TITLE_H: f32 = 36.0;
pub(super) const SCENE_H: f32 = 130.0;

pub(super) fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}

pub(super) fn rgb_u32(c: COLORREF) -> u32 {
    ((c.0 & 0xff) << 16) | (c.0 & 0xff00) | ((c.0 >> 16) & 0xff)
}

pub(super) fn blend(bg: COLORREF, fg: COLORREF, alpha: u32) -> COLORREF {
    let a = alpha.min(255);
    let ch = |shift: u32| {
        (((bg.0 >> shift) & 0xff) * (255 - a) + ((fg.0 >> shift) & 0xff) * a + 127) / 255
    };
    COLORREF(ch(0) | (ch(8) << 8) | (ch(16) << 16))
}

pub(super) fn brighten_or_darken(c: COLORREF, factor: f32) -> COLORREF {
    let ch =
        |shift: u32| ((((c.0 >> shift) & 0xff) as f32 * factor).round()).clamp(0.0, 255.0) as u32;
    COLORREF(ch(0) | (ch(8) << 8) | (ch(16) << 16))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Theme {
    pub paper: COLORREF,
    pub text: COLORREF,
    pub sub: COLORREF,
    pub line: COLORREF,
    pub dim: COLORREF,
    pub accent: COLORREF,
    pub on_accent: COLORREF,
    pub soft: COLORREF,
    pub good: COLORREF,
    pub warn: COLORREF,
    pub bad: COLORREF,
    pub close_hover: COLORREF,
    pub hover_fg: COLORREF,
    pub hover_alpha: u32,
}

pub(super) const LIGHT: Theme = Theme {
    paper: COLORREF(0x00ff_ffff),
    text: COLORREF(0x003e_2315),
    sub: COLORREF(0x007f_6452),
    line: COLORREF(0x00ec_ded4),
    dim: COLORREF(0x008b_7362),
    accent: COLORREF(0x00ec_5f26),
    on_accent: COLORREF(0x00ff_ffff),
    soft: COLORREF(0x00ff_f5ef),
    good: COLORREF(0x005c_8006),
    warn: COLORREF(0x0004_5c9e),
    bad: COLORREF(0x003b_38c0),
    close_hover: COLORREF(0x001c_2bc4),
    hover_fg: COLORREF(0x0060_3716),
    hover_alpha: 13,
};

pub(super) const DARK: Theme = Theme {
    paper: COLORREF(0x0034_231b),
    text: COLORREF(0x00ff_f5ef),
    sub: COLORREF(0x00e2_cbbd),
    line: COLORREF(0x0065_4d41),
    dim: COLORREF(0x00d3_b7a5),
    accent: COLORREF(0x00ff_b3_8a),
    on_accent: COLORREF(0x0046_240e),
    soft: COLORREF(0x0050_3526),
    good: COLORREF(0x00bd_e661),
    warn: COLORREF(0x0076_c6ff),
    bad: COLORREF(0x009e_99ff),
    close_hover: COLORREF(0x001c_2bc4),
    hover_fg: COLORREF(0x00ff_c6ad),
    hover_alpha: 28,
};

impl Theme {
    pub fn for_dark(dark: bool) -> Self {
        if dark {
            DARK
        } else {
            LIGHT
        }
    }

    pub fn dot_color(&self, state: LinkState) -> COLORREF {
        match state {
            LinkState::Online => self.good,
            LinkState::Error => self.bad,
            LinkState::Waiting | LinkState::Degraded => self.warn,
            LinkState::Connecting => self.accent,
            LinkState::Offline => self.dim,
        }
    }
}

pub(super) fn dip(dpi: u32, v: f32) -> i32 {
    (v * dpi as f32 / 96.0).round() as i32
}

/// Box metrics used by GPUI/Taffy for the approved compact screenshots: the
/// origin and the length are each snapped independently instead of rounding
/// both edges. This keeps 1 px field/border edges aligned at 125% scaling.
pub(super) fn box_rect(dpi: u32, x: f32, y: f32, w: f32, h: f32) -> RECT {
    let s = dpi as f32 / 96.0;
    let left = (x * s).floor() as i32;
    let top = (y * s).floor() as i32;
    RECT {
        left,
        top,
        right: left + (w * s).floor() as i32,
        bottom: top + (h * s).floor() as i32,
    }
}

pub(super) fn rect_dip(dpi: u32, x: f32, y: f32, w: f32, h: f32) -> RECT {
    RECT {
        left: dip(dpi, x),
        top: dip(dpi, y),
        right: dip(dpi, x + w),
        bottom: dip(dpi, y + h),
    }
}

pub(super) fn edges(dpi: u32, x0: f32, y0: f32, x1: f32, y1: f32) -> RECT {
    RECT {
        left: dip(dpi, x0),
        top: dip(dpi, y0),
        right: dip(dpi, x1),
        bottom: dip(dpi, y1),
    }
}

pub(super) fn rect_w(r: RECT) -> i32 {
    r.right - r.left
}
pub(super) fn rect_h(r: RECT) -> i32 {
    r.bottom - r.top
}
pub(super) fn contains(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

const SWITCH_RADIUS: f32 = 11.0;

// Sample the pixel center against the same rounded rectangle used for painting.
pub(super) fn contains_round(r: RECT, dpi: u32, radius: f32, x: i32, y: i32) -> bool {
    if !contains(r, x, y) {
        return false;
    }
    let radius = (radius * dpi as f32 / 96.0).min(rect_w(r).min(rect_h(r)) as f32 / 2.0);
    let dx = (radius - (x - r.left).min(r.right - 1 - x) as f32 - 0.5).max(0.0);
    let dy = (radius - (y - r.top).min(r.bottom - 1 - y) as f32 - 0.5).max(0.0);
    dx * dx + dy * dy <= radius * radius
}

/// Pixel geometry for the fixed logical layout at one effective DPI.
pub(super) struct Layout {
    pub dpi: u32,
    pub w: i32,
    pub h: i32,
    pub title_h: i32,
    pub logo: RECT,
    pub btn_settings: RECT,
    pub btn_back: RECT,
    pub btn_min: RECT,
    pub btn_close: RECT,
    pub scene: RECT,
    pub heading: RECT,
    pub dot_center: (i32, i32),
    pub meta_text: RECT,
    pub field_user: RECT,
    pub field_pass: RECT,
    pub field_adapter: RECT,
    pub edit_user: RECT,
    pub edit_pass: RECT,
    pub eye: RECT,
    pub icon_user: RECT,
    pub icon_pass: RECT,
    pub icon_net: RECT,
    pub label_user: RECT,
    pub label_pass: RECT,
    pub label_net: RECT,
    pub adapter_value: RECT,
    pub chevron: RECT,
    pub remember_hit: RECT,
    pub auto_hit: RECT,
    pub remember_box: RECT,
    pub auto_box: RECT,
    pub remember_text: RECT,
    pub auto_text: RECT,
    pub action: RECT,
    pub summary_icon1: RECT,
    pub summary_icon2: RECT,
    pub summary_label1: RECT,
    pub summary_label2: RECT,
    pub summary_value1: RECT,
    pub summary_value2: RECT,
    pub settings_heading: RECT,
    pub switch_rows: [RECT; 4],
    pub switch_tracks: [RECT; 4],
    pub switch_titles: [RECT; 4],
    pub switch_details: [RECT; 4],
    pub version_left: RECT,
    pub version_right: RECT,
    pub spinner_center: (i32, i32),
}

impl Layout {
    pub fn switch_at(&self, x: i32, y: i32) -> Option<usize> {
        self.switch_tracks.iter().position(|&track| {
            contains_round(track, self.dpi, SWITCH_RADIUS, x, y)
        })
    }

    pub fn new(dpi: u32, line_h: i32) -> Self {
        let w = dip(dpi, WIDTH);
        let h = dip(dpi, HEIGHT);
        let title_h = dip(dpi, TITLE_H);
        let btn_settings = edges(dpi, 244.0, 0.0, 280.0, 36.0);
        let btn_back = edges(dpi, 0.0, 0.0, 36.0, 36.0);
        let btn_min = edges(dpi, 280.0, 0.0, 316.0, 36.0);
        let btn_close = edges(dpi, 316.0, 0.0, 352.0, 36.0);

        let field = |top: f32| box_rect(dpi, 22.0, top, 308.0, 40.0);
        let field_user = field(136.0);
        let field_pass = field(186.0);
        let field_adapter = field(236.0);
        let mid = |top: f32| dip(dpi, top + 20.0);
        let edit_h = line_h.max(dip(dpi, 18.0));
        let edit_rect = |left: f32, right: f32, top: f32| {
            let left = (left * dpi as f32 / 96.0).floor() as i32;
            let right = (right * dpi as f32 / 96.0).floor() as i32;
            RECT {
                left,
                top: mid(top) - edit_h / 2,
                right,
                bottom: mid(top) - edit_h / 2 + edit_h,
            }
        };
        let icon_rect = |cx: f32, cy: f32, size: f32| {
            rect_dip(dpi, cx - size / 2.0, cy - size / 2.0, size, size)
        };
        let row_text = |top: f32, x: f32, right: f32| {
            let mut r = edges(dpi, x, top, right, top + 40.0);
            r.top -= 1;
            r.bottom -= 1;
            r
        };
        let check_box = |x: f32| {
            let mut r = rect_dip(dpi, x, 291.5, 15.0, 15.0);
            r.top -= 1;
            r.bottom -= 1;
            r
        };

        let mut switch_rows = [RECT::default(); 4];
        let mut switch_tracks = [RECT::default(); 4];
        let mut switch_titles = [RECT::default(); 4];
        let mut switch_details = [RECT::default(); 4];
        for i in 0..4 {
            let top = 84.0 + i as f32 * 63.0;
            switch_rows[i] = rect_dip(dpi, 22.0, top, 308.0, 63.0);
            switch_tracks[i] = rect_dip(dpi, 290.0, top + 20.0, 40.0, 22.0);
            switch_titles[i] = edges(dpi, 22.0, top + 8.0, 278.0, top + 32.0);
            switch_details[i] = edges(dpi, 22.0, top + 32.0, 278.0, top + 54.0);
        }

        Self {
            dpi,
            w,
            h,
            title_h,
            logo: rect_dip(dpi, 13.0, 7.5, 21.0, 21.0),
            btn_settings,
            btn_back,
            btn_min,
            btn_close,
            scene: edges(dpi, 0.0, 0.0, WIDTH, SCENE_H),
            heading: edges(dpi, 22.0, 46.5, 250.0, 80.5),
            dot_center: (dip(dpi, 26.0), dip(dpi, 94.0)),
            meta_text: edges(dpi, 38.0, 85.6, 202.0, 123.6),
            field_user,
            field_pass,
            field_adapter,
            edit_user: edit_rect(102.0, 317.0, 136.0),
            edit_pass: edit_rect(102.0, 287.0, 186.0),
            eye: box_rect(dpi, 290.0, 190.0, 36.0, 32.0),
            icon_user: icon_rect(43.5, 156.0, 17.0),
            icon_pass: icon_rect(43.5, 206.0, 17.0),
            icon_net: icon_rect(43.5, 256.0, 17.0),
            label_user: row_text(136.0, 60.0, 96.0),
            label_pass: row_text(186.0, 60.0, 96.0),
            label_net: row_text(236.0, 60.0, 96.0),
            adapter_value: {
                let mut r = edges(dpi, 102.0, 236.0, 290.0, 276.0);
                r.top -= 1;
                r.bottom -= 1;
                r
            },
            chevron: icon_rect(312.0, 256.0, 17.0),
            remember_hit: edges(dpi, 23.0, 286.0, 106.0, 312.0),
            auto_hit: edges(dpi, 122.0, 286.0, 205.0, 312.0),
            remember_box: check_box(23.0),
            auto_box: check_box(122.0),
            remember_text: {
                let mut r = edges(dpi, 45.0, 286.0, 120.0, 312.0);
                r.top -= 1;
                r.bottom -= 1;
                r
            },
            auto_text: {
                let mut r = edges(dpi, 144.0, 286.0, 220.0, 312.0);
                r.top -= 1;
                r.bottom -= 1;
                r
            },
            action: box_rect(dpi, 22.0, 330.0, 308.0, 42.0),
            summary_icon1: icon_rect(30.5, 201.0, 17.0),
            summary_icon2: icon_rect(30.5, 257.0, 17.0),
            summary_label1: edges(dpi, 48.0, 173.0, 120.0, 229.0),
            summary_label2: edges(dpi, 48.0, 229.0, 120.0, 285.0),
            summary_value1: edges(dpi, 130.0, 173.0, 330.0, 229.0),
            summary_value2: edges(dpi, 130.0, 229.0, 330.0, 285.0),
            settings_heading: edges(dpi, 22.0, 49.0, 330.0, 79.0),
            switch_rows,
            switch_tracks,
            switch_titles,
            switch_details,
            version_left: edges(dpi, 22.0, 352.0, 180.0, 372.0),
            version_right: edges(dpi, 180.0, 352.0, 330.0, 372.0),
            spinner_center: (dip(dpi, 26.0), dip(dpi, 94.0)),
        }
    }

    /// Title-bar logo and brand text shift right on the settings page (back button).
    pub fn title_logo(&self, settings: bool) -> RECT {
        if settings {
            rect_dip(self.dpi, 43.0, 7.5, 21.0, 21.0)
        } else {
            self.logo
        }
    }
    pub fn title_brand(&self, settings: bool) -> RECT {
        let left = if settings { 71.0 } else { 41.0 };
        edges(self.dpi, left, 0.0, 238.0, 36.0)
    }
    pub fn title_icon_center(&self, cell: RECT) -> (i32, i32) {
        ((cell.left + cell.right) / 2, (cell.top + cell.bottom) / 2)
    }
}

/// Font set created once per UI/DPI. System fonts only; no embedded payload.
pub(super) struct Fonts {
    pub body: HFONT,
    pub body_medium: HFONT,
    pub edit: HFONT,
    pub label: HFONT,
    pub small: HFONT,
    pub action: HFONT,
    pub switch_title: HFONT,
    pub heading: HFONT,
    pub settings_heading: HFONT,
    pub brand: HFONT,
}

impl Fonts {
    pub fn new(dpi: u32) -> Self {
        let ui_face = winutil::resolve_system_family(&[
            "Microsoft YaHei UI",
            "Segoe UI Variable Text",
            "Segoe UI",
            "MS Shell Dlg 2",
        ]);
        let brand_face = winutil::resolve_system_family(&[
            "Segoe UI Semibold",
            "Segoe UI",
            "Microsoft YaHei UI",
        ]);
        let edit_face = winutil::resolve_system_family(&["Segoe UI", "Microsoft YaHei UI"]);
        let f = |size: i32, weight: i32, face: &[u16]| {
            winutil::create_font_face(size, dpi, weight, face)
        };
        let floor = |size: i32, weight: i32, face: &[u16]| {
            winutil::create_font_face_floor(size, dpi, weight, face)
        };
        Self {
            body: f(14, 400, &ui_face),
            body_medium: f(14, 500, &ui_face),
            edit: floor(14, 400, &edit_face),
            label: f(13, 400, &ui_face),
            small: f(12, 400, &ui_face),
            action: floor(15, 600, &ui_face),
            switch_title: floor(14, 600, &ui_face),
            heading: f(23, 700, &ui_face),
            settings_heading: f(21, 700, &ui_face),
            brand: f(13, 600, &brand_face),
        }
    }

    pub fn all(&self) -> [HFONT; 10] {
        [
            self.body,
            self.body_medium,
            self.edit,
            self.label,
            self.small,
            self.action,
            self.switch_title,
            self.heading,
            self.settings_heading,
            self.brand,
        ]
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.all() {
            winutil::delete_gdi(winutil::font_as_gdi(font));
        }
    }
}

/// 32-bit top-down DIB section with its own memory DC. Used for double
/// buffering and the tiny spinner patch; all handles are released on drop.
pub(super) struct Dib {
    pub hdc: HDC,
    pub hbmp: HBITMAP,
    old: HGDIOBJ,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let hdc = CreateCompatibleDC(None);
            if hdc.0.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0 as u32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbmp = match CreateDIBSection(Some(hdc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(b) => b,
                Err(_) => {
                    let _ = DeleteDC(hdc);
                    return None;
                }
            };
            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(hbmp.0));
                let _ = DeleteDC(hdc);
                return None;
            }
            let old = SelectObject(hdc, HGDIOBJ(hbmp.0));
            if old.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(hbmp.0));
                let _ = DeleteDC(hdc);
                return None;
            }
            Some(Self {
                hdc,
                hbmp,
                old,
                w,
                h,
            })
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.hdc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
            let _ = DeleteDC(self.hdc);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VecKind {
    Icon(Icon, u32),
    Logo,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct VecKey {
    kind: VecKind,
    size_px: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SceneKey {
    dark: bool,
    w: i32,
    h: i32,
}

pub(super) struct Gfx {
    pub dpi: u32,
    pub fonts: Fonts,
    pub surface: Option<Dib>,
    pub spinner_patch: Option<Dib>,
    vectors: Vec<(VecKey, SvgBmp)>,
    scene: Option<(SceneKey, SvgBmp)>,
    /// Last field: keeps GDI+ alive for exactly the lifetime of this UI's Gfx.
    _gdiplus: Option<gdiplus::SessionGuard>,
}

impl Gfx {
    pub fn new(dpi: u32) -> Self {
        let gdiplus = gdiplus::SessionGuard::acquire();
        Self {
            dpi,
            fonts: Fonts::new(dpi),
            surface: None,
            spinner_patch: None,
            vectors: Vec::new(),
            scene: None,
            _gdiplus: gdiplus,
        }
    }

    /// Install fonts for a new DPI and drop every device-dependent bitmap.
    /// The caller updates child controls with the new HFONT, then drops the
    /// returned old font set once no control references it.
    pub fn replace_fonts(&mut self, dpi: u32, new_fonts: Fonts) -> Fonts {
        self.dpi = dpi;
        self.surface = None;
        self.spinner_patch = None;
        self.vectors.clear();
        self.scene = None;
        std::mem::replace(&mut self.fonts, new_fonts)
    }

    pub fn clear_theme_caches(&mut self) {
        self.vectors
            .retain(|(key, _)| matches!(key.kind, VecKind::Logo));
        self.scene = None;
        self.spinner_patch = None;
        // The cached frame will be rebuilt with the new palette on next paint.
    }

    pub fn ensure_surface(&mut self, w: i32, h: i32) -> bool {
        if self.surface.as_ref().is_some_and(|s| s.w == w && s.h == h) {
            return true;
        }
        self.vectors
            .retain(|(key, _)| !matches!(key.kind, VecKind::Logo));
        self.surface = Dib::new(w, h);
        self.spinner_patch = None;
        self.surface.is_some()
    }

    fn vector_px(&mut self, kind: VecKind, size_px: i32) -> Option<&SvgBmp> {
        let size_px = size_px.max(1);
        let key = VecKey { kind, size_px };
        if let Some(pos) = self.vectors.iter().position(|(k, _)| *k == key) {
            return Some(&self.vectors[pos].1);
        }
        let bmp = match kind {
            VecKind::Icon(icon, rgb) => {
                let stroke = if icon == Icon::Tick { 2.5 } else { 1.75 };
                let svg = assets::icon_svg(icon, rgb, stroke);
                winutil::rasterize_svg(svg.as_bytes(), size_px as u32)?
            }
            VecKind::Logo => winutil::rasterize_app_svg(size_px as u32)?,
        };
        self.vectors.push((key, bmp));
        Some(&self.vectors.last()?.1)
    }

    pub fn icon_px(&mut self, icon: Icon, color: COLORREF, size_px: i32) -> Option<&SvgBmp> {
        self.vector_px(VecKind::Icon(icon, rgb_u32(color)), size_px)
    }

    pub fn logo_px(&mut self, size_px: i32) -> Option<&SvgBmp> {
        self.vector_px(VecKind::Logo, size_px)
    }

    pub fn scene(&mut self, dark: bool, w: i32, h: i32) -> Option<&SvgBmp> {
        let key = SceneKey { dark, w, h };
        if !self.scene.as_ref().is_some_and(|(k, _)| *k == key) {
            self.scene = None;
            let svg = assets::campus_svg(dark);
            let bmp =
                winutil::rasterize_svg_exact(svg.as_bytes(), w.max(1) as u32, h.max(1) as u32)?;
            self.scene = Some((key, bmp));
        }
        self.scene.as_ref().map(|(_, bmp)| bmp)
    }
}

// ---------------------------------------------------------------------------
// Shape batch with a GDI fallback when GDI+ cannot initialize
// ---------------------------------------------------------------------------

struct Shapes {
    dc: HDC,
    dpi: u32,
    canvas: Option<gdiplus::Canvas>,
}

impl Shapes {
    fn new(dc: HDC, dpi: u32) -> Self {
        Self {
            dc,
            dpi,
            canvas: gdiplus::Canvas::new(dc),
        }
    }

    fn fill_px_round(&mut self, r: RECT, radius: f32, color: COLORREF) {
        let x = r.left as f32;
        let y = r.top as f32;
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(c) = self.canvas.as_mut() {
            if c.fill_round(x, y, w, h, radius, color) {
                return;
            }
            self.canvas = None; // Release the HDC before the raw GDI fallback.
        }
        unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let brush = CreateSolidBrush(color);
            let old_pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            let old_brush = SelectObject(self.dc, HGDIOBJ(brush.0));
            let _ = RoundRect(
                self.dc,
                r.left,
                r.top,
                r.right,
                r.bottom,
                (radius * 2.0) as i32,
                (radius * 2.0) as i32,
            );
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }

    fn stroke_px_round(&mut self, r: RECT, radius: f32, width: f32, color: COLORREF) {
        let x = r.left as f32;
        let y = r.top as f32;
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(c) = self.canvas.as_mut() {
            if c.stroke_round(x, y, w, h, radius, width, color) {
                return;
            }
            self.canvas = None; // Release the HDC before the raw GDI fallback.
        }
        unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let inset = (width / 2.0).round().max(1.0) as i32;
            let pen = CreatePen(PS_SOLID, width.round().max(1.0) as i32, color);
            let old_pen = SelectObject(self.dc, HGDIOBJ(pen.0));
            let old_brush = SelectObject(self.dc, GetStockObject(NULL_BRUSH));
            let _ = RoundRect(
                self.dc,
                r.left + inset,
                r.top + inset,
                r.right - inset,
                r.bottom - inset,
                ((radius - inset as f32).max(0.0) * 2.0) as i32,
                ((radius - inset as f32).max(0.0) * 2.0) as i32,
            );
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    }

    fn fill_rect(&mut self, r: RECT, color: COLORREF) {
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(c) = self.canvas.as_mut() {
            if c.fill_rect(r.left as f32, r.top as f32, w, h, color) {
                return;
            }
            self.canvas = None; // Release the HDC before the raw GDI fallback.
        }
        unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let brush = CreateSolidBrush(color);
            FillRect(self.dc, &r, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }

    fn fill_ellipse(&mut self, r: RECT, color: COLORREF) {
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(c) = self.canvas.as_mut() {
            if c.fill_ellipse(r.left as f32, r.top as f32, w, h, color) {
                return;
            }
            self.canvas = None; // Release the HDC before the raw GDI fallback.
        }
        unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let brush = CreateSolidBrush(color);
            let old_pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            let old_brush = SelectObject(self.dc, HGDIOBJ(brush.0));
            let _ = Ellipse(self.dc, r.left, r.top, r.right, r.bottom);
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }

    fn fill_round_dip(&mut self, r: RECT, radius_dip: f32, color: COLORREF) {
        let radius = radius_dip * self.dpi as f32 / 96.0;
        self.fill_px_round(r, radius, color);
    }

    fn stroke_round_dip(&mut self, r: RECT, radius_dip: f32, width_dip: f32, color: COLORREF) {
        let scale = self.dpi as f32 / 96.0;
        let radius = radius_dip * scale;
        let width = (width_dip * scale).max(0.8);
        self.stroke_px_round(r, radius, width, color);
    }

    /// A crisp one-device-pixel border, matching the approved native preview.
    fn stroke_round_1px(&mut self, r: RECT, radius_dip: f32, color: COLORREF) {
        let radius = radius_dip * self.dpi as f32 / 96.0;
        self.stroke_px_round(r, radius, 1.0, color);
    }

    fn circle_dip(&mut self, cx: i32, cy: i32, radius_dip: f32, color: COLORREF) {
        let r = dip(self.dpi, radius_dip);
        self.fill_ellipse(
            RECT {
                left: cx - r,
                top: cy - r,
                right: cx + r,
                bottom: cy + r,
            },
            color,
        );
    }

    fn arc_dip(
        &mut self,
        cx: i32,
        cy: i32,
        radius_dip: f32,
        stroke_dip: f32,
        start: f32,
        sweep: f32,
        color: COLORREF,
    ) {
        let scale = self.dpi as f32 / 96.0;
        let radius = radius_dip * scale;
        let stroke = (stroke_dip * scale).max(1.0);
        if let Some(c) = self.canvas.as_mut() {
            if c.draw_arc(
                cx as f32 - radius,
                cy as f32 - radius,
                radius * 2.0,
                radius * 2.0,
                start,
                sweep,
                stroke,
                color,
            ) {
                return;
            }
            self.canvas = None; // Release the HDC before the raw GDI fallback.
        }
        unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let pen = CreatePen(PS_SOLID, stroke.round().max(1.0) as i32, color);
            let old_pen = SelectObject(self.dc, HGDIOBJ(pen.0));
            let old_brush = SelectObject(self.dc, GetStockObject(NULL_BRUSH));
            let a0 = start.to_radians();
            let a1 = (start + sweep).to_radians();
            let (x0, y0) = (cx as f32 + radius * a0.cos(), cy as f32 + radius * a0.sin());
            let (x1, y1) = (cx as f32 + radius * a1.cos(), cy as f32 + radius * a1.sin());
            let _ = Arc(
                self.dc,
                cx - radius as i32,
                cy - radius as i32,
                cx + radius as i32,
                cy + radius as i32,
                x1.round() as i32,
                y1.round() as i32,
                x0.round() as i32,
                y0.round() as i32,
            );
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    }
}

impl Drop for Shapes {
    fn drop(&mut self) {
        // End the GDI+ batch before any raw GDI text/icon call touches the DC.
        self.canvas = None;
    }
}

fn shrink(r: RECT, d: i32) -> RECT {
    RECT {
        left: r.left + d,
        top: r.top + d,
        right: r.right - d,
        bottom: r.bottom - d,
    }
}

fn expand(r: RECT, d: i32) -> RECT {
    shrink(r, -d)
}

unsafe fn draw_text(
    dc: HDC,
    font: HFONT,
    color: COLORREF,
    mut r: RECT,
    text: &str,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    use windows::Win32::Graphics::Gdi::*;
    if text.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let old = SelectObject(dc, winutil::font_as_gdi(font));
    let _ = SetBkMode(dc, TRANSPARENT);
    let _ = SetTextColor(dc, color);
    let mut value: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(dc, &mut value, &mut r, flags | DT_NOPREFIX);
    SelectObject(dc, old);
}

unsafe fn text_width(dc: HDC, font: HFONT, text: &str) -> i32 {
    use windows::Win32::Graphics::Gdi::*;
    let old = SelectObject(dc, winutil::font_as_gdi(font));
    let mut value: Vec<u16> = text.encode_utf16().collect();
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 2000,
        bottom: 100,
    };
    let _ = DrawTextW(
        dc,
        &mut value,
        &mut r,
        DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    r.right - r.left
}



unsafe fn blit_icon(
    gfx: &mut Gfx,
    dc: HDC,
    icon: Icon,
    color: COLORREF,
    size_px: i32,
    center: (i32, i32),
) {
    let size = size_px.max(1);
    let x = center.0 - size / 2;
    let y = center.1 - size / 2;
    if let Some(bmp) = gfx.icon_px(icon, color, size) {
        winutil::blit_svg(dc, bmp, x, y, size, size);
    }
}

fn rect_center(r: RECT) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

pub(super) fn draw_spinner_angle(
    dc: HDC,
    center: (i32, i32),
    dpi: u32,
    color: COLORREF,
    angle: f32,
) {
    let mut sh = Shapes::new(dc, dpi);
    sh.arc_dip(center.0, center.1, 5.5, 2.0, 45.0 + angle, 270.0, color);
    drop(sh);
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
    }
}

fn draw_switch(
    sh: &mut Shapes, track: RECT, t: f32, theme: Theme, hot: bool, pressed: bool, focused: bool,
) {
    let dpi = sh.dpi;
    let color = crate::ui::anim::lerp_color(theme.sub, theme.accent, t);
    let color = if hot { blend(color, theme.text, if pressed { 52 } else { 28 }) } else { color };
    sh.fill_round_dip(track, SWITCH_RADIUS, color);
    if focused {
        sh.stroke_round_dip(expand(track, dip(dpi, 3.0)), SWITCH_RADIUS + 3.0, 2.0, theme.accent);
    }
    let thumb = dip(dpi, 16.0);
    let pad = dip(dpi, 3.0);
    let travel = (rect_w(track) - 2 * pad - thumb).max(0);
    let x = (track.left + pad) as f32 + travel as f32 * t;
    let y = (track.top + track.bottom - thumb) as f32 * 0.5;
    // Preserve subpixel positions throughout the motion, especially at 96 DPI.
    if let Some(canvas) = sh.canvas.as_mut() {
        if canvas.fill_ellipse(x, y, thumb as f32, thumb as f32, theme.paper) {
            return;
        }
    }
    let (left, top) = (x.round() as i32, y.round() as i32);
    sh.fill_ellipse(RECT { left, top, right: left + thumb, bottom: top + thumb }, theme.paper);
}

/// Redraw only the moving tracks on the existing back buffer. The padding
/// covers the keyboard ring, without touching text or dividers.
pub(super) fn update_switches(ui: &mut Ui, changed: [bool; 4]) -> Option<RECT> {
    if ui.scene_dirty || !ui.page_settings { return None; }
    let dc = ui.gfx.as_ref()?.surface.as_ref()?.hdc;
    let theme = Theme::for_dark(ui.dark);
    let focused = ui.keyboard && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == ui.hwnd;
    let mut sh = Shapes::new(dc, ui.dpi);
    let mut dirty: Option<RECT> = None;
    for (i, moving) in changed.iter().enumerate() {
        if !moving { continue; }
        let track = ui.layout.switch_tracks[i];
        let area = expand(track, dip(ui.dpi, 6.0));
        sh.fill_rect(area, theme.paper);
        draw_switch(&mut sh, track, ui.switch_val[i], theme,
            ui.hover == Hit::Toggle(i), ui.pressed == Some(Hit::Toggle(i)),
            focused && ui.focus == Focus::Toggle(i));
        dirty.get_or_insert(area).bottom = area.bottom;
    }
    dirty
}

pub(super) unsafe fn draw_dropdown(
    gfx: &mut Gfx, dc: HDC, menu: &super::dropdown::Dropdown, theme: Theme,
    hover: Hit, pressed: Option<Hit>,
) {
    use windows::Win32::Graphics::Gdi::{GdiFlush, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER};
    let dpi = gfx.dpi;
    let panel = menu.panel(dpi);
    let slots = menu.first..menu.first + menu.rows();
    let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
    {
        let _ = GdiFlush();
        let mut sh = Shapes::new(dc, dpi);
        // Remove underlying controls even if the list contains only one device.
        sh.fill_rect(edges(dpi, 0.0, 278.0, WIDTH, HEIGHT), theme.paper);
        for (spread, alpha) in [(4.0, 5), (2.0, 10), (1.0, 16)] {
            let mut shadow = expand(panel, dip(dpi, spread));
            shadow.top += dip(dpi, 2.0);
            shadow.bottom += dip(dpi, 2.0);
            sh.fill_round_dip(shadow, 9.0 + spread, blend(theme.paper, theme.text, alpha));
        }
        sh.fill_round_dip(panel, 9.0, theme.paper);
        sh.stroke_round_1px(panel, 9.0, theme.line);
        for slot in slots.clone() {
            let row = menu.row(dpi, slot);
            let hot = if menu.keyboard { slot == menu.current } else { hover == Hit::OptionRow(slot) };
            let selected = slot == menu.selected;
            if selected || hot {
                let base = if selected { theme.soft } else { theme.paper };
                let amount = if pressed == Some(Hit::OptionRow(slot)) { 42 } else { 20 };
                let color = if hot { blend(base, theme.accent, amount) } else { base };
                sh.fill_round_dip(row, 5.0, color);
            }
            if slot > 0 {
                let color = if menu.list[slot - 1].is_up { theme.good } else { theme.dim };
                sh.circle_dip(row.right - dip(dpi, 57.0), rect_center(row).1, 2.75, color);
            }
        }
        let total = menu.list.len() + 1;
        if total > menu.rows() {
            let h = rect_h(panel) - dip(dpi, 16.0);
            let len = (h * menu.rows() as i32 / total as i32).max(dip(dpi, 10.0));
            let y = panel.top + dip(dpi, 8.0)
                + (h - len) * menu.first as i32 / (total - menu.rows()) as i32;
            sh.fill_round_dip(RECT {
                left: panel.right - dip(dpi, 7.0), right: panel.right - dip(dpi, 4.0),
                top: y, bottom: y + len,
            }, 1.5, theme.dim);
        }
    }
    let _ = GdiFlush();
    for slot in slots {
        let row = menu.row(dpi, slot);
        let selected = slot == menu.selected;
        if selected {
            blit_icon(gfx, dc, Icon::Tick, theme.accent, dip(dpi, 16.0),
                (row.left + dip(dpi, 16.0), rect_center(row).1));
        }
        let label = if slot == 0 { "自动选择".to_owned() } else { menu.list[slot - 1].display_name() };
        let name = RECT {
            left: row.left + dip(dpi, 32.0), right: row.right - dip(dpi, 69.0), ..row
        };
        draw_text(dc, gfx.fonts.label, if selected { theme.accent } else { theme.text }, name, &label, flags);
        if slot > 0 {
            let up = menu.list[slot - 1].is_up;
            let status = RECT { left: row.right - dip(dpi, 49.0), ..row };
            draw_text(dc, gfx.fonts.small, if up { theme.good } else { theme.sub },
                status, if up { "已连接" } else { "未连接" }, flags);
        }
    }
}

fn draw_field(sh: &mut Shapes, r: RECT, theme: Theme, focused: bool, hot: bool) {
    sh.fill_round_dip(r, 8.0, theme.paper);
    if focused {
        sh.stroke_round_dip(r, 8.0, 2.0, theme.accent);
    } else {
        let border = if hot { theme.dim } else { theme.line };
        sh.stroke_round_1px(r, 8.0, border);
    }
}

unsafe fn draw_campus(gfx: &mut Gfx, dc: HDC, layout: &Layout, dark: bool, left: i32) {
    let w = layout.w;
    let scene_h = layout.scene.bottom - layout.scene.top;
    if let Some(scene) = gfx.scene(dark, w, scene_h) {
        winutil::blit_svg(dc, scene, -left, 0, w, scene_h);
    }
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
    }
}

unsafe fn draw_brand(gfx: &mut Gfx, dc: HDC, layout: &Layout, dark: bool, page: bool) {
    use windows::Win32::Graphics::Gdi::{DT_LEFT, DT_SINGLELINE, DT_VCENTER};
    let theme = Theme::for_dark(dark);
    let logo_rect = layout.title_logo(page);
    let logo_size = rect_w(logo_rect).max(1);
    if let Some(bmp) = gfx.logo_px(logo_size) {
        winutil::blit_svg(dc, bmp, logo_rect.left, logo_rect.top, logo_size, logo_size);
    }
    let brand_rect = layout.title_brand(page);
    draw_text(
        dc,
        gfx.fonts.brand,
        theme.text,
        brand_rect,
        crate::install::APP_DISPLAY_NAME,
        DT_VCENTER | DT_SINGLELINE | DT_LEFT,
    );
}

unsafe fn draw_heading(gfx: &Gfx, dc: HDC, layout: &Layout, theme: Theme, heading: &str) {
    use windows::Win32::Graphics::Gdi::{DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER};
    let mut heading_rect = layout.heading;
    heading_rect.left -= 1;
    heading_rect.right -= 1;
    draw_text(
        dc,
        gfx.fonts.heading,
        theme.text,
        heading_rect,
        heading,
        DT_VCENTER | DT_SINGLELINE | DT_LEFT | DT_END_ELLIPSIS,
    );
}

unsafe fn draw_action_label(gfx: &mut Gfx, dc: HDC, action: RECT, theme: Theme, label: &str) {
    use windows::Win32::Graphics::Gdi::{DT_LEFT, DT_SINGLELINE, DT_VCENTER};
    let dpi = gfx.dpi;
    let tw = text_width(dc, gfx.fonts.action, label);
    let gap = dip(dpi, 10.0);
    let icon_sz = dip(dpi, 17.0);
    let total = tw + gap + icon_sz;
    let left = action.left + (rect_w(action) - total) / 2;
    let text_rect = RECT {
        left,
        top: action.top - 1,
        right: left + tw,
        bottom: action.bottom - 1,
    };
    draw_text(
        dc,
        gfx.fonts.action,
        theme.on_accent,
        text_rect,
        label,
        DT_VCENTER | DT_SINGLELINE | DT_LEFT,
    );
    let center = (
        left + tw + gap + icon_sz / 2,
        (action.top + action.bottom) / 2 - 1,
    );
    blit_icon(gfx, dc, Icon::Arrow, theme.on_accent, icon_sz, center);
}

/// Rebuild the complete off-screen frame. Only called when the scene data is
/// dirty; ordinary WM_PAINT requests just blit the cached surface.
pub(super) unsafe fn render_scene(ui: &mut Ui) {
    use windows::Win32::Graphics::Gdi::{
        GdiFlush, DT_CENTER, DT_EDITCONTROL, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE,
        DT_VCENTER, DT_WORDBREAK,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

    let dpi = ui.dpi;
    let theme = Theme::for_dark(ui.dark);
    let page = ui.page_settings;
    let vm = ui.vm.clone();
    let live = vm.active;
    let hover = ui.hover;
    let pressed = ui.pressed;
    let focus = ui.focus;
    let keyboard = ui.keyboard;
    let pass_revealed = ui.pass_revealed;
    let reduced = ui.reduced_motion;
    let dark = ui.dark;
    let hwnd = ui.hwnd;
    let hwnd_user = ui.hwnd_user;
    let hwnd_pass = ui.hwnd_pass;
    let switch_val = ui.switch_val;
    let spinner_angle = ui.spinner_angle;
    let layout = &ui.layout;
    let w = layout.w;
    let h = layout.h;
    let Some(gfx) = ui.gfx.as_mut() else {
        return;
    };
    if !gfx.ensure_surface(w, h) {
        return;
    }
    let dc = gfx.surface.as_ref().unwrap().hdc;
    let focus_hwnd = unsafe { GetFocus() };
    let show_focus = keyboard && focus_hwnd == hwnd;

    // 1. Opaque paper, then the cached campus illustration.
    {
        let mut sh = Shapes::new(dc, dpi);
        sh.fill_rect(
            RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            theme.paper,
        );
    }
    unsafe {
        let _ = GdiFlush();
    }
    if !page {
        draw_campus(gfx, dc, layout, dark, 0);
    }

    // 2. All anti-aliased shapes in one GDI+ batch.
    {
        let mut sh = Shapes::new(dc, dpi);
        if page {
            sh.fill_rect(edges(dpi, 0.0, 0.0, WIDTH, TITLE_H), theme.soft);
        }
        let base_bg = if page { theme.soft } else { theme.paper };
        let hover_bg = blend(base_bg, theme.hover_fg, theme.hover_alpha);
        for (hit, cell) in [
            (
                Hit::Settings,
                if page {
                    layout.btn_back
                } else {
                    layout.btn_settings
                },
            ),
            (Hit::Min, layout.btn_min),
            (Hit::Close, layout.btn_close),
        ] {
            if hover == hit {
                let c = if hit == Hit::Close {
                    theme.close_hover
                } else {
                    hover_bg
                };
                sh.fill_rect(cell, c);
            }
        }

        if !page {
            if live {
                sh.fill_rect(edges(dpi, 22.0, 228.5, 330.0, 229.5), theme.line);
            } else {
                let focus_user = focus_hwnd == hwnd_user;
                let focus_pass = focus_hwnd == hwnd_pass;
                let focus_adapter = ui.dropdown.is_some() || (focus == Focus::Adapter && show_focus);
                for (hit, r, focused) in [
                    (Hit::UserField, layout.field_user, focus_user),
                    (Hit::PassField, layout.field_pass, focus_pass),
                    (Hit::Adapter, layout.field_adapter, focus_adapter),
                ] {
                    draw_field(&mut sh, r, theme, focused, hover == hit);
                }
                if hover == Hit::Eye {
                    sh.fill_round_dip(
                        layout.eye,
                        6.0,
                        blend(theme.paper, theme.hover_fg, theme.hover_alpha),
                    );
                }
                for (on, bx) in [
                    (vm.toggles[1], layout.remember_box),
                    (vm.toggles[0], layout.auto_box),
                ] {
                    sh.fill_round_dip(bx, 4.0, if on { theme.accent } else { theme.paper });
                    sh.stroke_round_1px(bx, 4.0, if on { theme.accent } else { theme.dim });
                }
            }
            if live {
                let bg = if hover == Hit::Action {
                    blend(theme.paper, theme.hover_fg, theme.hover_alpha)
                } else {
                    theme.paper
                };
                sh.fill_round_dip(layout.action, 8.0, bg);
                sh.stroke_round_1px(layout.action, 8.0, theme.line);
            } else {
                let fill = if pressed == Some(Hit::Action) && hover == Hit::Action {
                    brighten_or_darken(theme.accent, 0.87)
                } else if hover == Hit::Action {
                    brighten_or_darken(theme.accent, 0.94)
                } else {
                    theme.accent
                };
                sh.fill_round_dip(layout.action, 8.0, fill);
            }
            let connecting = vm.link_state == LinkState::Connecting;
            if connecting {
                if reduced {
                    sh.arc_dip(
                        layout.spinner_center.0,
                        layout.spinner_center.1,
                        5.5,
                        2.0,
                        45.0,
                        270.0,
                        theme.accent,
                    );
                }
            } else {
                sh.circle_dip(
                    layout.dot_center.0,
                    layout.dot_center.1,
                    4.0,
                    theme.dot_color(vm.link_state),
                );
            }
        } else {
            for i in 0..4 {
                let row = layout.switch_rows[i];
                let bottom = ((row.bottom as f32) - dpi as f32 / 96.0).round() as i32;
                sh.fill_rect(
                    RECT {
                        left: row.left,
                        top: bottom.min(row.bottom - 1),
                        right: row.right,
                        bottom: row.bottom,
                    },
                    theme.line,
                );
                draw_switch(&mut sh, layout.switch_tracks[i], switch_val[i], theme,
                    hover == Hit::Toggle(i), pressed == Some(Hit::Toggle(i)),
                    show_focus && focus == Focus::Toggle(i));
            }
        }

        if show_focus {
            let ring_out = |sh: &mut Shapes, r: RECT, rad: f32| {
                let off = dip(dpi, 3.0);
                sh.stroke_round_dip(expand(r, off), rad + 3.0, 2.0, theme.accent);
            };
            let ring_in = |sh: &mut Shapes, r: RECT, inset: f32, rad: f32| {
                let off = dip(dpi, inset);
                sh.stroke_round_dip(shrink(r, off), rad, 2.0, theme.accent);
            };
            match focus {
                Focus::Settings => {
                    let cell = if page {
                        layout.btn_back
                    } else {
                        layout.btn_settings
                    };
                    ring_in(&mut sh, cell, 4.0, 0.0);
                }
                Focus::Min => ring_in(&mut sh, layout.btn_min, 4.0, 0.0),
                Focus::Close => ring_in(&mut sh, layout.btn_close, 4.0, 0.0),
                Focus::Eye if !page && !live => ring_out(&mut sh, layout.eye, 6.0),
                Focus::Remember if !page && !live => ring_out(&mut sh, layout.remember_box, 4.0),
                Focus::Auto if !page && !live => ring_out(&mut sh, layout.auto_box, 4.0),
                Focus::Action if !page => ring_out(&mut sh, layout.action, 8.0),
                _ => {}
            }
        }
    }
    unsafe {
        let _ = GdiFlush();
    }

    // 3. Native GDI text and cached SVG icons.
    let focus_user = !page && !live && focus_hwnd == hwnd_user;
    let focus_pass = !page && !live && focus_hwnd == hwnd_pass;
    let focus_adapter = ui.dropdown.is_some() || (!page && !live && focus == Focus::Adapter && show_focus);

    if page {
        blit_icon(
            gfx,
            dc,
            Icon::Back,
            theme.sub,
            dip(dpi, 17.0),
            layout.title_icon_center(layout.btn_back),
        );
    } else {
        blit_icon(
            gfx,
            dc,
            Icon::Gear,
            theme.sub,
            dip(dpi, 17.0),
            layout.title_icon_center(layout.btn_settings),
        );
    }
    blit_icon(
        gfx,
        dc,
        Icon::Minus,
        theme.sub,
        dip(dpi, 17.0),
        layout.title_icon_center(layout.btn_min),
    );
    let close_color = if hover == Hit::Close {
        rgb(255, 255, 255)
    } else {
        theme.sub
    };
    blit_icon(
        gfx,
        dc,
        Icon::Cross,
        close_color,
        dip(dpi, 17.0),
        layout.title_icon_center(layout.btn_close),
    );
    draw_brand(gfx, dc, layout, dark, page);

    if page {
        let mut heading_rect = layout.settings_heading;
        heading_rect.left -= 1;
        heading_rect.top -= 1;
        draw_text(
            dc,
            gfx.fonts.settings_heading,
            theme.text,
            heading_rect,
            "偏好设置",
            DT_VCENTER | DT_SINGLELINE | DT_LEFT,
        );
        let titles = ["启动后自动连接", "记住密码", "开机启动", "保留系统托盘"];
        let details = [
            "打开客户端时自动认证校园网",
            "下次连接时无需重新输入密码",
            "登录 Windows 后在后台启动",
            "关闭窗口后继续在托盘运行",
        ];
        for i in 0..4 {
            let mut title_rect = layout.switch_titles[i];
            title_rect.left -= 1;
            title_rect.top -= 1;
            let mut detail_rect = layout.switch_details[i];
            detail_rect.left -= 1;
            detail_rect.top -= 1;
            draw_text(
                dc,
                gfx.fonts.switch_title,
                theme.text,
                title_rect,
                titles[i],
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
            draw_text(
                dc,
                gfx.fonts.small,
                theme.sub,
                detail_rect,
                details[i],
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
        }
        draw_text(
            dc,
            gfx.fonts.small,
            theme.sub,
            layout.version_left,
            crate::install::APP_DISPLAY_NAME,
            DT_VCENTER | DT_SINGLELINE | DT_LEFT,
        );
        draw_text(
            dc,
            gfx.fonts.small,
            theme.sub,
            layout.version_right,
            concat!("v", env!("CARGO_PKG_VERSION")),
            DT_VCENTER | DT_SINGLELINE | DT_RIGHT,
        );
    } else {
        let heading = if vm.link_state == LinkState::Offline || vm.status_title.is_empty() {
            "校园网连接"
        } else {
            vm.status_title.as_str()
        };
        draw_heading(gfx, dc, layout, theme, heading);
        let detail = if vm.link_state == LinkState::Offline {
            "未连接".to_string()
        } else {
            vm.status_detail.clone()
        };
        let detail_color = if vm.link_state == LinkState::Error {
            theme.bad
        } else {
            theme.sub
        };
        draw_text(
            dc,
            gfx.fonts.label,
            detail_color,
            layout.meta_text,
            &detail,
            DT_WORDBREAK | DT_EDITCONTROL,
        );

        if live {
            blit_icon(
                gfx,
                dc,
                Icon::User,
                theme.sub,
                dip(dpi, 17.0),
                rect_center(layout.summary_icon1),
            );
            blit_icon(
                gfx,
                dc,
                Icon::Net,
                theme.sub,
                dip(dpi, 17.0),
                rect_center(layout.summary_icon2),
            );
            draw_text(
                dc,
                gfx.fonts.body,
                theme.sub,
                layout.summary_label1,
                "学号",
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
            draw_text(
                dc,
                gfx.fonts.body,
                theme.sub,
                layout.summary_label2,
                "网卡",
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
            let account = if vm.account.is_empty() { "—" } else { vm.account.as_str() };
            draw_text(
                dc,
                gfx.fonts.body_medium,
                theme.text,
                layout.summary_value1,
                account,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            draw_text(
                dc,
                gfx.fonts.body_medium,
                theme.text,
                layout.summary_value2,
                &vm.adapter_name,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        } else {
            blit_icon(
                gfx,
                dc,
                Icon::User,
                if focus_user { theme.accent } else { theme.dim },
                dip(dpi, 17.0),
                rect_center(layout.icon_user),
            );
            blit_icon(
                gfx,
                dc,
                Icon::Lock,
                if focus_pass { theme.accent } else { theme.dim },
                dip(dpi, 17.0),
                rect_center(layout.icon_pass),
            );
            blit_icon(
                gfx,
                dc,
                Icon::Net,
                if focus_adapter {
                    theme.accent
                } else {
                    theme.dim
                },
                dip(dpi, 17.0),
                rect_center(layout.icon_net),
            );
            for (r, label) in [
                (layout.label_user, "学号"),
                (layout.label_pass, "密码"),
                (layout.label_net, "网卡"),
            ] {
                draw_text(
                    dc,
                    gfx.fonts.label,
                    theme.sub,
                    r,
                    label,
                    DT_VCENTER | DT_SINGLELINE | DT_LEFT,
                );
            }
            let eye_rect = rect_dip(dpi, 308.0 - 9.0, 206.0 - 9.0, 18.0, 18.0);
            blit_icon(
                gfx,
                dc,
                if pass_revealed {
                    Icon::EyeHide
                } else {
                    Icon::EyeShow
                },
                theme.dim,
                rect_w(eye_rect),
                rect_center(eye_rect),
            );
            draw_text(
                dc,
                gfx.fonts.body,
                theme.text,
                layout.adapter_value,
                &vm.adapter_name,
                DT_VCENTER | DT_SINGLELINE | DT_LEFT | DT_END_ELLIPSIS,
            );
            blit_icon(
                gfx,
                dc,
                if ui.dropdown.is_some() { Icon::Up } else { Icon::Down },
                if ui.dropdown.is_some() { theme.accent } else { theme.dim },
                rect_w(layout.chevron).max(1),
                rect_center(layout.chevron),
            );
            let tick_px = dip(dpi, 13.0);
            if vm.toggles[1] {
                blit_icon(
                    gfx,
                    dc,
                    Icon::Tick,
                    theme.on_accent,
                    tick_px,
                    rect_center(layout.remember_box),
                );
            }
            if vm.toggles[0] {
                blit_icon(
                    gfx,
                    dc,
                    Icon::Tick,
                    theme.on_accent,
                    tick_px,
                    rect_center(layout.auto_box),
                );
            }
            draw_text(
                dc,
                gfx.fonts.label,
                theme.sub,
                layout.remember_text,
                "记住密码",
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
            draw_text(
                dc,
                gfx.fonts.label,
                theme.sub,
                layout.auto_text,
                "自动连接",
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
        }

        if live {
            let label = if vm.stopping {
                "正在断开…"
            } else {
                match vm.link_state {
                    LinkState::Online => "断开连接",
                    LinkState::Degraded => "停止重连",
                    _ => "取消连接",
                }
            };
            let mut action_rect = layout.action;
            action_rect.top -= 1;
            action_rect.bottom -= 1;
            draw_text(
                dc,
                gfx.fonts.action,
                theme.text,
                action_rect,
                label,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let label = if !vm.connect_enabled {
                "查看详情"
            } else if vm.link_state == LinkState::Error {
                "重新连接"
            } else {
                "连接网络"
            };
            draw_action_label(gfx, dc, layout.action, theme, label);
        }
    }

    if let Some(menu) = &ui.dropdown {
        draw_dropdown(gfx, dc, menu, theme, hover, pressed);
    }

    // 4. Animated spinner: save the static patch once per frame, then overlay
    //    the rotating arc. Idle/static states never take this path.
    if !page && vm.link_state == LinkState::Connecting && !reduced {
        let center = layout.spinner_center;
        let pr = spinner_patch_rect(center, dpi, w, h);
        let pw = rect_w(pr);
        let ph = rect_h(pr);
        let recreate = !gfx
            .spinner_patch
            .as_ref()
            .is_some_and(|p| p.w == pw && p.h == ph);
        if recreate {
            gfx.spinner_patch = Dib::new(pw, ph);
        }
        if let Some(patch) = gfx.spinner_patch.as_ref() {
            unsafe {
                use windows::Win32::Graphics::Gdi::{BitBlt, SRCCOPY};
                let _ = BitBlt(patch.hdc, 0, 0, pw, ph, Some(dc), pr.left, pr.top, SRCCOPY);
                let _ = GdiFlush();
            }
            draw_spinner_angle(dc, center, dpi, theme.accent, spinner_angle);
        }
    }
}
