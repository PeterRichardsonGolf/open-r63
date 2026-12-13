//! A window that exists only in memory: fixed size, events come from `push`.

use std::collections::VecDeque;

use super::{HostEvent, Screen, WindowBackend};

#[derive(Debug)]
pub struct HeadlessBackend {
    w: u32,
    h: u32,
    events: VecDeque<HostEvent>,
    pub title: String,
    pub created: bool,
    screens: Vec<Screen>,
    /// The screens are named only after this many reads (a host that names them late).
    screens_after: u32,
    reads: u32,
}

impl HeadlessBackend {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            events: VecDeque::new(),
            title: String::new(),
            created: false,
            screens: Vec::new(),
            screens_after: 0,
            reads: 0,
        }
    }

    /// A backend that reports these screens, from the `after`-th read on (0: at once).
    pub fn with_screens(mut self, screens: Vec<Screen>, after: u32) -> Self {
        self.screens = screens;
        self.screens_after = after;
        self
    }

    pub fn push(&mut self, e: HostEvent) {
        self.events.push_back(e);
    }
}

impl WindowBackend for HeadlessBackend {
    fn create(&mut self, title: &str, w: u32, h: u32, _borderless: bool) -> Result<(), String> {
        self.title = title.to_owned();
        self.w = w;
        self.h = h;
        self.created = true;
        Ok(())
    }

    fn pump(&mut self) -> Vec<HostEvent> {
        self.events.drain(..).collect()
    }

    fn screens(&mut self, _wait: bool) -> Vec<Screen> {
        self.reads += 1;
        if self.reads > self.screens_after { self.screens.clone() } else { Vec::new() }
    }

    fn reports_screens(&self) -> bool {
        !self.screens.is_empty()
    }

    fn client_size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    fn set_size(&mut self, w: u32, h: u32) {
        self.w = w;
        self.h = h;
    }

    fn set_title(&mut self, title: &str) {
        self.title = title.to_owned();
    }

    fn window_handle(&self) -> Option<raw_window_handle::RawWindowHandle> {
        None
    }

    fn display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle> {
        None
    }
}
