//! Fixed visual assets for the compact client. SVGs are rasterized once per
//! UI/DPI/theme into cached DIB sections and never parsed during WM_PAINT.

use std::borrow::Cow;

const CAMPUS_DAY: &str = include_str!("../../../resources/campus.svg");
const APP_LOGO: &str = include_str!("../../../resources/app.svg");

/// Day and night campus illustration. The night variant uses exactly the
/// palette and opacity treatment that was approved in the GPUI preview.
pub fn campus_svg(dark: bool) -> Cow<'static, str> {
    if !dark {
        return Cow::Borrowed(CAMPUS_DAY);
    }
    Cow::Owned(
        CAMPUS_DAY
            .replace("#ffffff", "#1b2334")
            .replace("#e4efff", "#263a60")
            .replace("opacity=\"1\">", "opacity=\".58\">")
            .replace("class=\"moon\" display=\"none\"", "class=\"moon\"")
            .replace("class=\"day\"", "display=\"none\"")
            .replace("class=\"cloud\"", "opacity=\".22\""),
    )
}

/// Original three-ring logo, tinted with the approved light/dark brand color.
pub fn logo_svg(rgb: u32) -> String {
    APP_LOGO.replace("#0F6CBD", &format!("#{rgb:06x}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Gear,
    Minus,
    Cross,
    Back,
    Arrow,
    Down,
    Up,
    Tick,
    User,
    Lock,
    EyeShow,
    EyeHide,
    Net,
    Folder,
    Info,
    Shortcut,
}

/// Stroke icon from the HTML prototype, on the shared 24×24 viewBox.
pub fn icon_svg(icon: Icon, rgb: u32, stroke_width: f32) -> String {
    let shape = match icon {
        Icon::Gear => {
            r#"<path d="m10 2-.6 2.3-2.5 1.4-2.3-.6-2 3.5 1.6 1.7v3.4l-1.6 1.7 2 3.5 2.3-.6 2.5 1.4L10 22h4l.6-2.3 2.5-1.4 2.3.6 2-3.5-1.6-1.7v-3.4l1.6-1.7-2-3.5-2.3.6-2.5-1.4L14 2z"/><circle cx="12" cy="12" r="3.6"/>"#
        }
        Icon::Minus => r#"<path d="M4 12h16"/>"#,
        Icon::Cross => r#"<path d="M5 5l14 14M19 5 5 19"/>"#,
        Icon::Back => r#"<path d="M20 12H4m7-7-7 7 7 7"/>"#,
        Icon::Arrow => r#"<path d="M4 12h16m-7-7 7 7-7 7"/>"#,
        Icon::Info => r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5m0-9v.25"/>"#,
        Icon::Shortcut => r#"<path d="M13 5h6v6m0-6L9 15m0-9H5a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-4"/>"#,
        Icon::Folder => {
            r#"<path d="M2 7V5a2 2 0 0 1 2-2h5l3 3h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V7Zm0 2h20"/>"#
        }
        Icon::Down => r#"<path d="m6 9 6 6 6-6"/>"#,
        Icon::Up => r#"<path d="m6 15 6-6 6 6"/>"#,
        Icon::Tick => r#"<path d="m4 12 5 5L20 6"/>"#,
        Icon::User => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21v-1a8 6 0 0 1 16 0v1"/>"#,
        Icon::Lock => {
            r#"<rect x="4.5" y="10" width="15" height="11" rx="2.5"/><path d="M8 10V7a4 4 0 1 1 8 0v3m-4 5v2"/>"#
        }
        Icon::EyeShow => {
            r#"<path d="M2 12q10-15 20 0-10 15-20 0Z"/><circle cx="12" cy="12" r="3"/>"#
        }
        Icon::EyeHide => {
            r#"<path d="M3 3l18 18M9 5.4Q16 3 22 12l-2 3m-3 3q-8 5-15-6l3-4m4 1a4 4 0 0 0 6 6"/>"#
        }
        Icon::Net => {
            r#"<path d="M4 4h16a1 1 0 0 1 1 1v12h-5v3H8v-3H3V5a1 1 0 0 1 1-1ZM7.5 8v3m3-3v3m3-3v3m3-3v3"/>"#
        }
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#{rgb:06x}" stroke-width="{stroke_width}" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"##
    )
}
