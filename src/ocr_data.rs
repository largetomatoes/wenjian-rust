use serde::{Deserialize, Serialize};

pub const CACHE_REVISION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageRect {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl PageRect {
    pub(crate) fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }


    pub fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f64::is_finite)
            && self.width > 0.0
            && self.height > 0.0
            && (self.x.abs() + self.y.abs() + self.width + self.height) < 1.0e8
    }

}

#[derive(Serialize, Deserialize)]
pub(crate) struct Glyph {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) bounds: PageRect,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Line {
    pub(crate) text: String,
    pub(crate) bounds: PageRect,
    pub(crate) horizontal: [f64; 2],
    pub(crate) glyphs: Vec<Glyph>,
}

#[derive(Serialize, Deserialize)]
pub struct OcrPage {
    pub(crate) revision: u32,
    pub(crate) lines: Vec<Line>,
}

impl OcrPage {
    pub fn usable(&self) -> bool {
        self.revision == CACHE_REVISION && !self.lines.is_empty()
    }

}
