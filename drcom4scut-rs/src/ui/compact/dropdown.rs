//! In-window adapter picker. Slot 0 is automatic, 1.. are controller slots.
use windows::Win32::Foundation::RECT;

use super::paint::{contains_round, rect_dip};
use crate::model::Adapter;

const VISIBLE: usize = 3;

pub(super) struct Dropdown {
    pub list: Vec<Adapter>,
    pub selected: usize,
    pub current: usize,
    pub first: usize,
    pub keyboard: bool,
    pub dirty: bool,
    wheel_delta: i32,
}

impl Dropdown {
    pub fn new(list: Vec<Adapter>, selected: usize, keyboard: bool) -> Self {
        let mut menu = Self {
            list, selected, current: selected, first: 0, keyboard, dirty: false, wheel_delta: 0,
        };
        menu.reveal(selected);
        menu
    }

    pub fn rows(&self) -> usize {
        (self.list.len() + 1).min(VISIBLE)
    }

    pub fn panel(&self, dpi: u32) -> RECT {
        rect_dip(dpi, 22.0, 280.0, 308.0, 8.0 + self.rows() as f32 * 32.0)
    }

    pub fn row(&self, dpi: u32, slot: usize) -> RECT {
        let top = 284.0 + (slot - self.first) as f32 * 32.0;
        rect_dip(dpi, 26.0, top, if self.list.len() >= VISIBLE { 293.0 } else { 300.0 }, 32.0)
    }

    pub fn at(&self, dpi: u32, x: i32, y: i32) -> Option<usize> {
        (self.first..self.first + self.rows())
            .find(|&i| contains_round(self.row(dpi, i), dpi, 5.0, x, y))
    }

    fn reveal(&mut self, slot: usize) {
        self.current = slot.min(self.list.len());
        self.first = self.first.min(self.current).max((self.current + 1).saturating_sub(VISIBLE));
    }

    pub fn navigate(&mut self, key: u32) {
        let last = self.list.len();
        let next = match key {
            0x24 => 0, // Home
            0x23 => last,
            0x21 => self.current.saturating_sub(VISIBLE),
            0x22 => self.current + VISIBLE,
            0x26 => self.current.saturating_sub(1),
            0x28 => self.current + 1,
            _ => return,
        };
        self.keyboard = true;
        self.dirty = true;
        self.reveal(next);
    }

    pub fn wheel(&mut self, delta: i16) {
        self.wheel_delta += delta as i32;
        let steps = self.wheel_delta / 120;
        self.wheel_delta %= 120;
        if steps != 0 { self.scroll(-steps); }
    }

    fn scroll(&mut self, delta: i32) {
        self.keyboard = false;
        self.dirty = true;
        self.first = self.first.saturating_add_signed(delta as isize)
            .min(self.list.len() + 1 - self.rows());
        self.current = self.current.clamp(self.first, self.first + self.rows() - 1);
    }

    pub fn refresh(&mut self, list: Vec<Adapter>, selected: usize) {
        let current = if self.current == 0 {
            0
        } else {
            let old = &self.list[self.current - 1];
            crate::adapters::match_identity(&old.id, &old.mac, &list)
                .map_or(selected, |i| i + 1)
        };
        self.list = list;
        self.selected = selected;
        self.first = self.first.min(self.list.len() + 1 - self.rows());
        self.reveal(current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(n: usize) -> Vec<Adapter> {
        (0..n).map(|i| Adapter {
            id: i.to_string(), name: format!("网卡 {i}"), mac: String::new(),
            is_up: true, has_ipv4_gateway: true,
        }).collect()
    }

    #[test]
    fn all_slots_reachable_within_fixed_window() {
        for n in [0, 1, 2, 3, 12] {
            let mut m = Dropdown::new(cards(n), n, true);
            for dpi in [93, 96, 120, 144, 288] {
                assert!(m.panel(dpi).bottom < super::super::paint::dip(dpi, 392.0));
                m.navigate(0x24);
                for i in 0..=n {
                    let r = m.row(dpi, i);
                    assert_eq!(m.at(dpi, r.left + 20, (r.top + r.bottom) / 2), Some(i));
                    m.navigate(0x28);
                }
                m.scroll(-100);
                assert_eq!(m.first, 0);
                m.scroll(100);
                assert_eq!(m.first + m.rows(), n + 1);
            }
        }
    }

    #[test]
    fn touchpad_deltas_accumulate_until_one_notch() {
        let mut m = Dropdown::new(cards(6), 0, false);
        for _ in 0..3 { m.wheel(-30); }
        assert_eq!(m.first, 0);
        m.wheel(-30);
        assert_eq!(m.first, 1);
        m.wheel(120);
        assert_eq!(m.first, 0);
    }

    #[test]
    fn refresh_preserves_highlight_by_identity() {
        let mut m = Dropdown::new(cards(5), 1, true);
        m.navigate(0x28);
        let mut list = cards(5);
        list.reverse();
        m.refresh(list, 5);
        assert_eq!(m.current, 4);
        m.refresh(Vec::new(), 0);
        assert_eq!((m.first, m.current), (0, 0));
    }
}
