//! Drawing soft-edged shapes into a bitmap with transparency. The colours in it are already
//! multiplied by their opacity, which is what Windows expects.

use crate::layout::Rect;

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// Rows from the top, 0xAARRGGBB.
    pub pixels: Vec<u32>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Canvas {
            w,
            h,
            pixels: vec![0; w * h],
        }
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// Fill a rectangle with rounded corners. `colour` is 0xRRGGBB.
    pub fn fill(&mut self, r: Rect, radius: f64, colour: u32, opacity: f64) {
        self.shape(
            r,
            radius,
            |distance| (0.5 - distance).clamp(0.0, 1.0) * opacity,
            colour,
        );
    }

    /// Draw a line of `width` along the inside of a rounded rectangle.
    pub fn outline(&mut self, r: Rect, radius: f64, width: f64, colour: u32) {
        let cover = |distance: f64| {
            (0.5 - distance).clamp(0.0, 1.0) * (0.5 + distance + width).clamp(0.0, 1.0)
        };
        self.shape(r, radius, cover, colour);
    }

    /// Draw a square picture of `size` pixels centred on `(cx, cy)`.
    pub fn picture(&mut self, pixels: &[u32], size: usize, (cx, cy): (f64, f64)) {
        let left = (cx - size as f64 / 2.0).round() as isize;
        let top = (cy - size as f64 / 2.0).round() as isize;
        for (i, &over) in pixels.iter().enumerate() {
            let x = left + (i % size) as isize;
            let y = top + (i / size) as isize;
            if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
                let under = &mut self.pixels[y as usize * self.w + x as usize];
                *under = blend(*under, over);
            }
        }
    }

    /// Draw something in one colour. `cover` has the opacity of each pixel, in rows of `w`.
    pub fn mask(&mut self, cover: &[u8], w: usize, (left, top): (f64, f64), colour: u32) {
        let (left, top) = (left.round() as isize, top.round() as isize);
        for (i, &opacity) in cover.iter().enumerate().filter(|(_, o)| **o > 0) {
            let (x, y) = (left + (i % w) as isize, top + (i / w) as isize);
            if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
                let under = &mut self.pixels[y as usize * self.w + x as usize];
                *under = blend(*under, premultiply(colour, opacity as f64 / 255.0));
            }
        }
    }

    /// `cover` turns the distance from the shape's edge, negative inside, into an opacity.
    fn shape(&mut self, r: Rect, radius: f64, cover: impl Fn(f64) -> f64, colour: u32) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let (cx, cy) = r.center();
        let (half_w, half_h) = (r.w / 2.0 - radius, r.h / 2.0 - radius);
        let span = |from: f64, to: f64, max: usize| {
            (from.floor().max(0.0) as usize)..(to.ceil().max(0.0) as usize).min(max)
        };
        for y in span(r.y, r.bottom(), self.h) {
            for x in span(r.x, r.right(), self.w) {
                let dx = (x as f64 + 0.5 - cx).abs() - half_w;
                let dy = (y as f64 + 0.5 - cy).abs() - half_h;
                let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                let opacity = cover(distance);
                if opacity > 0.0 {
                    let under = &mut self.pixels[y * self.w + x];
                    *under = blend(*under, premultiply(colour, opacity));
                }
            }
        }
    }
}

fn premultiply(colour: u32, opacity: f64) -> u32 {
    let part = |shift: u32| (((colour >> shift) & 0xff) as f64 * opacity).round() as u32;
    ((opacity * 255.0).round() as u32) << 24 | part(16) << 16 | part(8) << 8 | part(0)
}

fn blend(under: u32, over: u32) -> u32 {
    let see_through = 255 - (over >> 24);
    let part = |shift: u32| {
        let sum = ((over >> shift) & 0xff) + (((under >> shift) & 0xff) * see_through + 127) / 255;
        sum.min(255) << shift
    };
    part(24) | part(16) | part(8) | part(0)
}

/// The colour that stands for an icon: the average of what it shows, kept dark enough for the
/// icon and white words to stand out on it.
pub fn icon_colour(pixels: &[u32]) -> u32 {
    let (mut sum, mut weight) = ([0u64; 3], 0u64);
    for p in pixels {
        weight += (p >> 24) as u64;
        for (s, shift) in sum.iter_mut().zip([16, 8, 0]) {
            *s += ((p >> shift) & 0xff) as u64;
        }
    }
    if weight == 0 {
        return 0x4a5560;
    }
    let [r, g, b] = sum.map(|s| (s * 255 / weight).min(255) as u32 * 45 / 100);
    r << 16 | g << 8 | b
}
