//! A small canvas the boards are drawn on: rectangles, discs and
//! bitmap glyphs, each clipped to the picture.

use crate::schema::Body;

pub(super) type Rgb = [u8; 3];

/// An opaque picture being drawn.
pub(super) struct Canvas {
    pub w: u32,
    pub h: u32,
    px: Vec<u8>,
}

impl Canvas {
    /// A `w`×`h` picture filled with `c` (a side is kept under 4096).
    pub fn new(w: u32, h: u32, c: Rgb) -> Self {
        let (w, h) = (w.clamp(1, 4096), h.clamp(1, 4096));
        let px = [c[0], c[1], c[2], 255].repeat(w as usize * h as usize);
        Self { w, h, px }
    }

    /// One pixel; outside the picture nothing is drawn.
    pub fn set(&mut self, x: i64, y: i64, c: Rgb) {
        if x >= 0 && y >= 0 && x < i64::from(self.w) && y < i64::from(self.h) {
            let at = (y as usize * self.w as usize + x as usize) * 4;
            self.px[at..at + 3].copy_from_slice(&c);
        }
    }

    pub fn rect(&mut self, x: i64, y: i64, w: i64, h: i64, c: Rgb) {
        for yy in y.max(0)..(y + h).min(i64::from(self.h)) {
            for xx in x.max(0)..(x + w).min(i64::from(self.w)) {
                self.set(xx, yy, c);
            }
        }
    }

    /// A filled disc of radius `r` around (`cx`, `cy`).
    pub fn disc(&mut self, cx: i64, cy: i64, r: i64, c: Rgb) {
        for y in -r..=r {
            for x in -r..=r {
                if x * x + y * y <= r * r {
                    self.set(cx + x, cy + y, c);
                }
            }
        }
    }

    /// A bitmap (`#` is ink) drawn at (`x`, `y`), each cell `scale`
    /// wide: `fill` inside, and `edge` — when given — on the `rim`
    /// pixels around the ink, so the shape reads on any ground.
    #[allow(clippy::too_many_arguments)]
    pub fn mask(&mut self, x: i64, y: i64, rows: &[&str], scale: i64, fill: Rgb, edge: Option<Rgb>, rim: i64) {
        let ink = |px: i64, py: i64| {
            px >= 0
                && py >= 0
                && rows.get((py / scale) as usize).and_then(|r| r.as_bytes().get((px / scale) as usize)) == Some(&b'#')
        };
        let (w, h) = (rows.first().map_or(0, |r| r.len()) as i64 * scale, rows.len() as i64 * scale);
        for py in -rim..h + rim {
            for px in -rim..w + rim {
                if ink(px, py) {
                    self.set(x + px, y + py, fill);
                } else if let Some(edge) = edge
                    && (-rim..=rim).any(|dy| (-rim..=rim).any(|dx| ink(px + dx, py + dy)))
                {
                    self.set(x + px, y + py, edge);
                }
            }
        }
    }

    /// The picture as a body.
    pub fn body(&self) -> Option<Body> {
        crate::game::picture(self.w, self.h, &self.px, 1)
    }
}

/// The 5×7 glyph of a board coordinate (`a`–`h`, `1`–`8`).
pub(super) fn glyph(c: char) -> Option<[&'static str; 7]> {
    Some(match c {
        'a' => [".....", ".....", ".###.", "....#", ".####", "#...#", ".####"],
        'b' => ["#....", "#....", "####.", "#...#", "#...#", "#...#", "####."],
        'c' => [".....", ".....", ".####", "#....", "#....", "#....", ".####"],
        'd' => ["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####"],
        'e' => [".....", ".....", ".###.", "#...#", "#####", "#....", ".####"],
        'f' => ["..##.", ".#...", "####.", ".#...", ".#...", ".#...", ".#..."],
        'g' => [".....", ".####", "#...#", "#...#", ".####", "....#", ".###."],
        'h' => ["#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#"],
        '1' => ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."],
        '2' => [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
        '3' => ["####.", "....#", "....#", ".###.", "....#", "....#", "####."],
        '4' => ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."],
        '5' => ["#####", "#....", "####.", "....#", "....#", "#...#", ".###."],
        '6' => [".###.", "#....", "#....", "####.", "#...#", "#...#", ".###."],
        '7' => ["#####", "....#", "...#.", "..#..", "..#..", "..#..", "..#.."],
        '8' => [".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."],
        _ => return None,
    })
}
