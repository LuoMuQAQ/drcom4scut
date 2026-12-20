//! Setup and uninstall use the client artwork, font cache and geometry. Child HWNDs own
//! native editing, focus, accessibility and automatic checkbox state.
use super::*;
use crate::ui::compact::window;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;

pub fn placement(display_dpi: u32, anchor: Option<RECT>, work: RECT) -> (u32, RECT) {
    window::placement(display_dpi, anchor, work)
}

pub fn initial_placement() -> (u32, RECT) {
    let (dpi, work) = unsafe { window::monitor_at_cursor(HWND::default()) };
    placement(dpi, None, work)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Configure,
    Running,
    Cancelling,
    Ready,
    Reboot,
    RetryDriver,
    Failed,
}

impl Page {
    pub fn busy(self) -> bool {
        matches!(self, Self::Running | Self::Cancelling)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Browse,
    Minimize,
    Close,
    Primary,
    Keep,
    Remove,
    Cancel,
}

pub struct Controls {
    pub path: RECT,
    pub browse: RECT,
    pub desktop: RECT,
    pub open_client: RECT,
    pub action: RECT,
    pub remove: RECT,
    pub remove_driver: RECT,
    pub minimize: RECT,
    pub close: RECT,
}

pub struct Renderer {
    gfx: Gfx,
    layout: Layout,
    dark: bool,
}

// Leave room for the installation directory label above the first client field.
const PATH_OFFSET: f32 = 26.0;
const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"), " · x64");

fn shift_down(mut r: RECT, offset: i32) -> RECT {
    r.top += offset;
    r.bottom += offset;
    r
}

impl Renderer {
    pub fn new(dpi: u32, dark: bool) -> Self {
        let gfx = Gfx::new(dpi);
        let layout = Layout::new(dpi, winutil::measure_line_height(gfx.fonts.edit));
        Self { gfx, layout, dark }
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        self.gfx.clear_theme_caches();
    }

    pub fn paper(&self) -> COLORREF {
        Theme::for_dark(self.dark).paper
    }

    pub fn text(&self) -> COLORREF {
        Theme::for_dark(self.dark).text
    }

    pub fn edit_font(&self) -> HFONT {
        self.gfx.fonts.edit
    }

    pub fn body_font(&self) -> HFONT {
        self.gfx.fonts.body
    }

    pub fn controls(&self) -> Controls {
        let l = &self.layout;
        let dpi = l.dpi;
        let dy = dip(dpi, PATH_OFFSET);
        Controls {
            path: RECT {
                left: l.label_user.left,
                right: dip(dpi, 274.0),
                ..shift_down(l.edit_user, dy)
            },
            browse: shift_down(edges(dpi, 278.0, 140.0, 326.0, 172.0), dy),
            desktop: rect_dip(dpi, 22.0, 216.0, 312.0, 34.0),
            open_client: rect_dip(dpi, 22.0, 280.0, 312.0, 34.0),
            action: l.action,
            // A second click on the continue button must never confirm deletion.
            remove: box_rect(dpi, 22.0, 276.0, 308.0, 42.0),
            remove_driver: box_rect(dpi, 22.0, 286.0, 312.0, 34.0),
            minimize: l.btn_min,
            close: l.btn_close,
        }
    }

    unsafe fn header(&mut self, dc: HDC, title: &str, detail: &str, dot: COLORREF) {
        let l = &self.layout;
        let dpi = l.dpi;
        let t = Theme::for_dark(self.dark);
        let gfx = &mut self.gfx;
        Shapes::new(dc, dpi).fill_rect(edges(dpi, 0.0, 0.0, WIDTH, HEIGHT), t.paper);
        draw_campus(gfx, dc, l, self.dark, 0);
        draw_brand(gfx, dc, l, self.dark, false);
        draw_heading(gfx, dc, l, t, title);
        Shapes::new(dc, dpi).circle_dip(l.dot_center.0, l.dot_center.1, 4.0, dot);
        draw_text(
            dc,
            gfx.fonts.label,
            t.sub,
            l.meta_text,
            detail,
            DT_WORDBREAK | DT_EDITCONTROL,
        );
    }

    /// # Safety
    /// The destination must be a valid DC for the duration of the call.
    pub unsafe fn paint_uninstall(
        &mut self,
        dc: HDC,
        confirm: bool,
        directory: &str,
        driver: Option<&str>,
        remove_driver: bool,
    ) {
        let t = Theme::for_dark(self.dark);
        if confirm {
            self.header(dc, "确认卸载", "此操作无法撤销", t.bad);
        } else {
            self.header(dc, "卸载 TideLink", VERSION, t.dim);
        }
        let dpi = self.layout.dpi;
        let gfx = &mut self.gfx;
        let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let row = |left, top, bottom| edges(dpi, left, top, 330.0, bottom);
        let icon = |gfx: &mut Gfx, kind, y| {
            blit_icon(
                gfx,
                dc,
                kind,
                t.sub,
                dip(dpi, 17.0),
                (dip(dpi, 30.5), dip(dpi, y)),
            );
        };
        if confirm {
            icon(gfx, Icon::Folder, 146.0);
            draw_text(
                dc,
                gfx.fonts.label,
                t.sub,
                row(48.0, 134.0, 158.0),
                "安装位置",
                single,
            );
            draw_text(
                dc,
                gfx.fonts.edit,
                t.text,
                row(22.0, 162.0, 188.0),
                directory,
                DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS,
            );
            Shapes::new(dc, dpi).fill_rect(row(22.0, 197.0, 198.0), t.line);
            draw_text(
                dc,
                gfx.fonts.body,
                t.text,
                row(22.0, 206.0, 230.0),
                "将删除已保存的账号、密码、设置和日志。",
                single,
            );
            let (color, note) = match driver {
                Some(driver) if remove_driver => (
                    t.bad,
                    format!("将打开 {driver} 卸载向导，可能影响其他软件。"),
                ),
                Some(driver) => (t.sub, format!("将保留 {driver} 驱动。")),
                None => (t.sub, "不会更改网络驱动。".to_owned()),
            };
            draw_text(
                dc,
                gfx.fonts.label,
                color,
                row(22.0, 232.0, 270.0),
                &note,
                DT_WORDBREAK | DT_EDITCONTROL,
            );
            return;
        }

        let entries = [
            (Icon::User, "账号与设置", "删除保存的账号、密码和客户端配置"),
            (Icon::Folder, "程序文件", "移除客户端、认证核心和日志"),
            (
                Icon::Shortcut,
                "快捷方式与系统条目",
                "移除桌面、开始菜单快捷方式和卸载入口",
            ),
        ];
        for (i, (kind, title, detail)) in entries.into_iter().enumerate() {
            let top = 130.0 + 51.0 * i as f32;
            icon(gfx, kind, top + 15.0);
            draw_text(
                dc,
                gfx.fonts.switch_title,
                t.text,
                row(48.0, top + 3.0, top + 27.0),
                title,
                single,
            );
            draw_text(
                dc,
                gfx.fonts.small,
                t.sub,
                row(48.0, top + 25.0, top + 45.0),
                detail,
                single,
            );
            Shapes::new(dc, dpi).fill_rect(row(22.0, top + 50.0, top + 51.0), t.line);
        }
        if driver.is_some() {
            return;
        }
        icon(gfx, Icon::Net, 304.0);
        draw_text(
            dc,
            gfx.fonts.label,
            t.sub,
            row(48.0, 290.0, 318.0),
            "未检测到可卸载的网络驱动",
            single,
        );
    }

    /// # Safety
    /// The destination must be a valid DC for the duration of the call.
    pub unsafe fn paint(
        &mut self,
        dc: HDC,
        page: Page,
        message: &str,
        path: &str,
        percent: u32,
        path_focus: bool,
        error: bool,
    ) {
        let l = &self.layout;
        let dpi = l.dpi;
        let t = Theme::for_dark(self.dark);
        let row = |top, bottom| edges(dpi, 22.0, top, 330.0, bottom);
        let single = DT_SINGLELINE | DT_VCENTER;
        let wrap = DT_WORDBREAK | DT_EDITCONTROL | DT_WORD_ELLIPSIS;
        let (title, detail, dot) = match page {
            Page::Configure => ("安装 TideLink", VERSION, t.dim),
            Page::Running => ("正在安装", "请保持窗口打开", t.accent),
            Page::Cancelling => ("正在取消", "等待当前步骤结束", t.warn),
            Page::Ready => ("安装完成", "客户端已就绪", t.good),
            Page::Reboot => ("请重启电脑", "重启后驱动生效", t.warn),
            Page::RetryDriver => ("驱动待安装", "客户端已安装", t.warn),
            Page::Failed => ("安装未完成", "可返回修改设置", t.bad),
        };
        self.header(dc, title, detail, dot);
        let l = &self.layout;
        let gfx = &mut self.gfx;

        if page == Page::Configure {
            let dy = dip(dpi, PATH_OFFSET);
            let field = shift_down(l.field_user, dy);
            draw_text(
                dc,
                gfx.fonts.switch_title,
                t.text,
                row(131.0, 155.0),
                "安装位置",
                single,
            );
            {
                let mut sh = Shapes::new(dc, dpi);
                draw_field(&mut sh, field, t, path_focus, false);
                if error {
                    sh.stroke_round_dip(field, 8.0, 2.0, t.bad);
                }
                sh.fill_rect(row(262.0, 263.0), t.line);
            }
            let color = if path_focus { t.accent } else { t.dim };
            blit_icon(
                gfx,
                dc,
                Icon::Folder,
                color,
                dip(dpi, 17.0),
                rect_center(shift_down(l.icon_user, dy)),
            );
            let note_color = if error { t.bad } else { t.sub };
            blit_icon(
                gfx,
                dc,
                if error { Icon::Info } else { Icon::Net },
                note_color,
                dip(dpi, 17.0),
                (dip(dpi, 30.5), dip(dpi, 293.0)),
            );
            draw_text(
                dc,
                gfx.fonts.label,
                note_color,
                edges(dpi, 48.0, 284.0, 330.0, 326.0),
                message,
                wrap,
            );
            return;
        }

        let divider = match page {
            Page::Running | Page::Cancelling => 262.0,
            Page::Ready => 207.0,
            _ => 249.0,
        };
        if page.busy() {
            let pct = percent.min(100);
            let track = row(174.0, 180.0);
            {
                let mut sh = Shapes::new(dc, dpi);
                sh.fill_round_dip(track, 3.0, t.line);
                if pct > 0 {
                    let width = (rect_w(track) * pct as i32 / 100).max(1);
                    let fill = RECT {
                        right: track.left + width,
                        ..track
                    };
                    sh.fill_round_dip(fill, 3.0, t.accent);
                }
            }
            draw_text(
                dc,
                gfx.fonts.switch_title,
                t.text,
                row(136.0, 164.0),
                "安装进度",
                single,
            );
            draw_text(
                dc,
                gfx.fonts.body_medium,
                t.accent,
                row(136.0, 164.0),
                &format!("{pct}%"),
                single | DT_RIGHT,
            );
            draw_text(dc, gfx.fonts.label, t.sub, row(194.0, 260.0), message, wrap);
        } else {
            // Keep short results grouped like the connected client summary.
            // Long worker diagnostics get the entire space above the divider.
            let mut bounds = row(136.0, divider - 2.0);
            let old = SelectObject(dc, winutil::font_as_gdi(gfx.fonts.label));
            let mut content: Vec<_> = message.encode_utf16().collect();
            let height = DrawTextW(
                dc,
                &mut content,
                &mut bounds,
                DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            let caption = if page == Page::Ready { 145.0 } else { 160.0 };
            let top = if height <= dip(dpi, divider - caption - 22.0) {
                blit_icon(
                    gfx,
                    dc,
                    Icon::Info,
                    t.sub,
                    dip(dpi, 17.0),
                    (dip(dpi, 30.5), dip(dpi, caption)),
                );
                draw_text(
                    dc,
                    gfx.fonts.label,
                    t.sub,
                    edges(dpi, 48.0, caption - 12.0, 330.0, caption + 12.0),
                    "安装详情",
                    single,
                );
                caption + 18.0
            } else {
                136.0
            };
            draw_text(
                dc,
                gfx.fonts.label,
                t.text,
                row(top, divider - 2.0),
                message,
                wrap,
            );
        }
        Shapes::new(dc, dpi).fill_rect(row(divider, divider + 1.0), t.line);
        let top = divider + 9.0;
        blit_icon(
            gfx,
            dc,
            Icon::Folder,
            t.sub,
            dip(dpi, 17.0),
            (dip(dpi, 30.5), dip(dpi, top + 11.0)),
        );
        draw_text(
            dc,
            gfx.fonts.label,
            t.sub,
            edges(dpi, 48.0, top, 330.0, top + 22.0),
            "安装位置",
            single,
        );
        draw_text(
            dc,
            gfx.fonts.edit,
            t.text,
            row(top + 24.0, top + 48.0),
            path,
            single | DT_PATH_ELLIPSIS,
        );
    }

    /// # Safety
    /// `dc` must belong to the button being painted, with a local origin.
    pub unsafe fn button(
        &mut self,
        dc: HDC,
        r: RECT,
        kind: Button,
        label: &str,
        hot: bool,
        pressed: bool,
        focused: bool,
        disabled: bool,
    ) {
        let l = &self.layout;
        let dpi = l.dpi;
        let t = Theme::for_dark(self.dark);
        let gfx = &mut self.gfx;
        let hover = blend(t.paper, t.hover_fg, t.hover_alpha);
        Shapes::new(dc, dpi).fill_rect(r, t.paper);
        match kind {
            Button::Minimize | Button::Close => {
                let close = kind == Button::Close;
                let cell = if close { l.btn_close } else { l.btn_min };
                if hot {
                    Shapes::new(dc, dpi).fill_rect(r, if close { t.close_hover } else { hover });
                } else {
                    draw_campus(gfx, dc, l, self.dark, cell.left);
                }
                let icon = if close { Icon::Cross } else { Icon::Minus };
                let color = if close && hot {
                    rgb(255, 255, 255)
                } else {
                    t.sub
                };
                blit_icon(gfx, dc, icon, color, dip(dpi, 17.0), rect_center(r));
            }
            Button::Browse => {
                if hot || pressed {
                    Shapes::new(dc, dpi).fill_round_dip(
                        r,
                        6.0,
                        if pressed { t.line } else { hover },
                    );
                }
                draw_text(
                    dc,
                    gfx.fonts.label,
                    t.accent,
                    r,
                    label,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                );
            }
            Button::Primary | Button::Keep => {
                let color = if pressed {
                    brighten_or_darken(t.accent, 0.87)
                } else if hot {
                    brighten_or_darken(t.accent, 0.94)
                } else {
                    t.accent
                };
                Shapes::new(dc, dpi).fill_round_dip(r, 8.0, color);
                if kind == Button::Keep {
                    draw_text(
                        dc,
                        gfx.fonts.action,
                        t.on_accent,
                        r,
                        label,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                    );
                } else {
                    draw_action_label(gfx, dc, r, t, label);
                }
            }
            Button::Remove | Button::Cancel => {
                let danger = kind == Button::Remove;
                {
                    let mut sh = Shapes::new(dc, dpi);
                    if !disabled && (hot || pressed) {
                        let fill = if danger {
                            blend(t.paper, t.bad, if pressed { 48 } else { 24 })
                        } else if pressed {
                            t.line
                        } else {
                            hover
                        };
                        sh.fill_round_dip(r, 8.0, fill);
                    }
                    sh.stroke_round_1px(r, 8.0, if danger { t.bad } else { t.line });
                }
                draw_text(
                    dc,
                    gfx.fonts.action,
                    if disabled {
                        t.dim
                    } else if danger {
                        t.bad
                    } else {
                        t.text
                    },
                    r,
                    label,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                );
            }
        }
        if focused && !disabled {
            let color = if matches!(kind, Button::Primary | Button::Keep) {
                t.on_accent
            } else {
                t.accent
            };
            Shapes::new(dc, dpi).stroke_round_dip(shrink(r, dip(dpi, 3.0)), 5.0, 1.5, color);
        }
    }
}

pub(crate) unsafe fn paint_option(
    dc: HDC,
    r: RECT,
    dpi: u32,
    dark: bool,
    font: HFONT,
    label: &str,
    checked: bool,
    hot: bool,
    pressed: bool,
    focused: bool,
) {
    let theme = Theme::for_dark(dark);
    let track = rect_dip(dpi, 268.0, 6.0, 40.0, 22.0);
    {
        let mut sh = Shapes::new(dc, dpi);
        sh.fill_rect(r, theme.paper);
        draw_switch(
            &mut sh,
            track,
            if checked { 1.0 } else { 0.0 },
            theme,
            hot,
            pressed,
            focused,
        );
    }
    let text = RECT {
        right: track.left - dip(dpi, 10.0),
        ..r
    };
    draw_text(
        dc,
        font,
        theme.text,
        text,
        label,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
    );
}
