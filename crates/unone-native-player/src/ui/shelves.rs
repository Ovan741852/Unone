//! Windows in a square texture, packed in rows from top to bottom, a pixel apart.

/// A row: its top, its height, and where its next window goes.
struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}

pub(super) struct Shelves {
    side: u32,
    rows: Vec<Shelf>,
    /// The next row starts here.
    top: u32,
}

impl Shelves {
    pub(super) fn new(side: u32) -> Self {
        Self { side, rows: Vec::new(), top: 0 }
    }

    pub(super) fn side(&self) -> u32 {
        self.side
    }

    /// How far down its rows reach.
    pub(super) fn top(&self) -> u32 {
        self.top
    }

    /// Room for a window; None when it is larger than the texture or there is none left.
    pub(super) fn take(&mut self, size: [u32; 2]) -> Option<[u32; 2]> {
        if size[0] > self.side || size[1] > self.side {
            return None;
        }
        for shelf in &mut self.rows {
            if size[1] <= shelf.height && shelf.height <= size[1] * 3 / 2 + 8 && shelf.next_x + size[0] <= self.side {
                let at = [shelf.next_x, shelf.y];
                shelf.next_x += size[0] + 1;
                return Some(at);
            }
        }
        let height = size[1].div_ceil(4) * 4;
        if self.top + height > self.side {
            return None;
        }
        self.rows.push(Shelf { y: self.top, height, next_x: size[0] + 1 });
        let at = [0, self.top];
        self.top += height + 1;
        Some(at)
    }
}
