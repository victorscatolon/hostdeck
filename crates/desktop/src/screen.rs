use crate::wire;
use hostdeck_core::{Error, Result};

/// Beyond this, a change becomes the rectangle around everything that changed.
const MAX_RECTS: usize = 32;
/// Largest screen accepted from a server, in pixels: 8K.
const MAX_PIXELS: usize = 7680 * 4320;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    pub fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    fn right(self) -> u32 {
        u32::from(self.x) + u32::from(self.width)
    }
    fn bottom(self) -> u32 {
        u32::from(self.y) + u32::from(self.height)
    }
    fn area(self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }
    fn union(self, o: Self) -> Self {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        // Both fit in the screen, whose sides are `u16`.
        let size = |end: u32, start: u16| u16::try_from(end - u32::from(start)).unwrap_or(u16::MAX);
        Self {
            x,
            y,
            width: size(self.right().max(o.right()), x),
            height: size(self.bottom().max(o.bottom()), y),
        }
    }
}

/// Copy of the remote screen, in RGBA, and what changed since the last frame. What changes twice
/// before the UI asks again goes out once, with the latest pixels.
#[derive(Debug)]
pub struct Screen {
    width: u16,
    height: u16,
    pixels: Vec<u8>,
    dirty: Vec<Rect>,
}

impl Screen {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let mut screen = Self {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            dirty: Vec::new(),
        };
        screen.resize(width, height)?;
        Ok(screen)
    }

    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// Black until the server draws again.
    pub fn resize(&mut self, width: u16, height: u16) -> Result<()> {
        let pixels = usize::from(width) * usize::from(height);
        if pixels == 0 || pixels > MAX_PIXELS {
            return Err(Error::invalid(format!(
                "the server announced a screen of {width}x{height}"
            )));
        }
        self.pixels.clear();
        self.pixels.resize(pixels * 4, 0);
        for p in self.pixels.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        (self.width, self.height) = (width, height);
        self.dirty = vec![Rect::new(0, 0, width, height)];
        Ok(())
    }

    fn check(&self, r: Rect) -> Result<()> {
        if r.right() <= u32::from(self.width) && r.bottom() <= u32::from(self.height) {
            return Ok(());
        }
        Err(Error::invalid("the server drew outside the screen"))
    }

    fn row(&self, r: Rect, row: usize) -> std::ops::Range<usize> {
        let start = ((usize::from(r.y) + row) * usize::from(self.width) + usize::from(r.x)) * 4;
        start..start + usize::from(r.width) * 4
    }

    /// Four bytes per pixel. `bgr` when blue comes first; the fourth byte is ignored.
    pub fn draw(&mut self, r: Rect, pixels: &[u8], bgr: bool) -> Result<()> {
        self.check(r)?;
        if pixels.len() != r.area() * 4 {
            return Err(Error::invalid("the server sent an incomplete picture"));
        }
        if r.area() == 0 {
            return Ok(());
        }
        for (i, line) in pixels.chunks_exact(usize::from(r.width) * 4).enumerate() {
            let range = self.row(r, i);
            let target = &mut self.pixels[range];
            target.copy_from_slice(line);
            for p in target.as_chunks_mut::<4>().0 {
                if bgr {
                    p.swap(0, 2);
                }
                p[3] = 255;
            }
        }
        self.mark(r);
        Ok(())
    }

    /// Moves a piece of the screen; the two places may overlap.
    pub fn copy(&mut self, from: Rect, x: u16, y: u16) -> Result<()> {
        let to = Rect { x, y, ..from };
        self.check(from)?;
        self.check(to)?;
        if from.area() == 0 {
            return Ok(());
        }
        let rows = usize::from(from.height);
        let mut one = |i| {
            let source = self.row(from, i);
            let start = self.row(to, i).start;
            self.pixels.copy_within(source, start);
        };
        if to.y > from.y {
            (0..rows).rev().for_each(&mut one);
        } else {
            (0..rows).for_each(&mut one);
        }
        self.mark(to);
        Ok(())
    }

    fn mark(&mut self, new: Rect) {
        let covers = |a: Rect, b: Rect| {
            a.x <= b.x && a.y <= b.y && a.right() >= b.right() && a.bottom() >= b.bottom()
        };
        if self.dirty.iter().any(|r| covers(*r, new)) {
            return;
        }
        self.dirty.retain(|r| !covers(new, *r));
        // Joins what is side by side, such as the tiles most encodings send.
        let mut new = new;
        while let Some(i) = self
            .dirty
            .iter()
            .position(|r| r.union(new).area() <= r.area() + new.area())
        {
            new = self.dirty.swap_remove(i).union(new);
        }
        self.dirty.push(new);
        if self.dirty.len() > MAX_RECTS
            && let Some(all) = self.dirty.iter().copied().reduce(Rect::union)
        {
            self.dirty = vec![all];
        }
    }

    pub fn changed(&self) -> bool {
        !self.dirty.is_empty()
    }

    /// Message with everything that changed since the last one.
    pub fn take_frame(&mut self) -> Option<Vec<u8>> {
        if self.dirty.is_empty() {
            return None;
        }
        let rects = std::mem::take(&mut self.dirty);
        let bytes = rects.iter().map(|r| 8 + r.area() * 3).sum();
        let count = u16::try_from(rects.len()).unwrap_or(u16::MAX);
        let mut out = wire::frame_header(count, self.width, self.height, bytes);
        for r in rects {
            wire::rect_header(&mut out, r);
            for i in 0..usize::from(r.height) {
                let line = self.pixels[self.row(r, i)].as_chunks::<4>().0;
                let start = out.len();
                out.resize(start + line.len() * 3, 0);
                for (to, p) in out[start..].as_chunks_mut::<3>().0.iter_mut().zip(line) {
                    *to = [p[0], p[1], p[2]];
                }
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(r: Rect, value: u8) -> Vec<u8> {
        vec![value; r.area() * 4]
    }
    fn pixel(s: &Screen, x: usize, y: usize) -> &[u8] {
        let at = (y * usize::from(s.width) + x) * 4;
        &s.pixels[at..at + 4]
    }
    fn clean(width: u16, height: u16) -> Screen {
        let mut s = Screen::new(width, height).unwrap();
        s.take_frame();
        s
    }

    #[test]
    fn a_frame_has_the_header_the_ui_expects() {
        let mut s = clean(10, 5);
        assert!(s.take_frame().is_none());
        s.draw(Rect::new(1, 2, 2, 1), &[3, 2, 1, 0, 6, 5, 4, 0], true)
            .unwrap();
        let expected = [
            1, 0, 1, 0, 10, 0, 5, 0, // frame, RGB, 1 rect, 10x5
            1, 0, 2, 0, 2, 0, 1, 0, // rect
            1, 2, 3, 4, 5, 6,
        ];
        assert_eq!(s.take_frame().unwrap(), expected);
        assert!(!s.changed());
    }

    #[test]
    fn tiles_are_joined_and_repeated_changes_go_once() {
        let mut s = clean(64, 64);
        for x in [0, 16, 32, 48] {
            let r = Rect::new(x, 0, 16, 16);
            s.draw(r, &fill(r, 1), false).unwrap();
            s.draw(r, &fill(r, 2), false).unwrap();
        }
        assert_eq!(s.dirty, [Rect::new(0, 0, 64, 16)]);
        assert_eq!(pixel(&s, 63, 15), [2, 2, 2, 255]);
    }

    #[test]
    fn scattered_changes_become_one_rectangle() {
        let mut s = clean(1000, 1000);
        for i in 0..100 {
            let r = Rect::new(i * 10, i * 10, 1, 1);
            s.draw(r, &fill(r, 9), false).unwrap();
        }
        assert!(s.dirty.len() <= MAX_RECTS);
        for i in 0..100 {
            let covered = |r: &Rect| {
                (u32::from(r.x)..r.right()).contains(&(i * 10))
                    && (u32::from(r.y)..r.bottom()).contains(&(i * 10))
            };
            assert!(s.dirty.iter().any(covered), "{i}");
        }
    }

    #[test]
    fn copies_overlapping_pieces() {
        for (from, to) in [(0u16, 1u16), (1, 0)] {
            let mut s = clean(4, 4);
            for y in 0..4 {
                let r = Rect::new(0, y, 4, 1);
                s.draw(r, &fill(r, y as u8 + 1), false).unwrap();
            }
            s.copy(Rect::new(0, from, 4, 3), 0, to).unwrap();
            for i in 0..3 {
                assert_eq!(
                    pixel(&s, 0, usize::from(to) + i)[0] as usize,
                    usize::from(from) + i + 1
                );
            }
        }
    }

    #[test]
    fn a_hostile_server_cannot_leave_the_screen() {
        let mut s = clean(4, 4);
        for r in [Rect::new(3, 0, 2, 1), Rect::new(65535, 65535, 65535, 65535)] {
            assert!(s.draw(r, &[], false).is_err());
            assert!(s.copy(r, 0, 0).is_err());
        }
        assert!(s.draw(Rect::new(0, 0, 2, 2), &[0; 15], false).is_err());
        assert!(s.copy(Rect::new(0, 0, 2, 2), 3, 3).is_err());
        assert!(s.resize(0, 4).is_err());
        assert!(s.resize(65535, 65535).is_err());
        assert_eq!(s.size(), (4, 4));
        s.draw(Rect::new(4, 4, 0, 0), &[], false).unwrap();
        assert!(!s.changed());
    }
}
