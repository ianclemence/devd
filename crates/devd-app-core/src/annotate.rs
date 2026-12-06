//! Drawing on a picture before attaching it: geometry, hit bounds and pixels.
//!
//! The window draws the image letterboxed and the marks in view coordinates, but
//! a mark is stored in the picture's own pixels, so resizing the panel does not
//! move it. The rasterizer is deliberately here rather than in the window: a
//! saved annotation is a claim about pixels, and a test can check that every
//! pixel written lies inside the picture and within the width of its stroke.

/// A point in an image, in its own pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Where the picture sits inside the view when it is drawn with `contain`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// Image pixels per view pixel.
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Fit an image into a view without stretching it, centred.
pub fn fit(view_width: f32, view_height: f32, image_width: u32, image_height: u32) -> Fit {
    if view_width <= 0.0 || view_height <= 0.0 || image_width == 0 || image_height == 0 {
        return Fit {
            scale: 0.0,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
    }
    let (iw, ih) = (image_width as f32, image_height as f32);
    let scale = (view_width / iw).min(view_height / ih);
    let (width, height) = (iw * scale, ih * scale);
    Fit {
        scale,
        x: (view_width - width) / 2.0,
        y: (view_height - height) / 2.0,
        width,
        height,
    }
}

impl Fit {
    /// A point in the view as a point in the image, or `None` in the letterbox.
    pub fn to_image(&self, x: f32, y: f32) -> Option<Point> {
        if self.scale <= 0.0 {
            return None;
        }
        let px = x - self.x;
        let py = y - self.y;
        if px < 0.0 || py < 0.0 || px >= self.width || py >= self.height {
            return None;
        }
        Some(Point::new(px / self.scale, py / self.scale))
    }

    /// A point in the image as a point in the view.
    pub fn to_view(&self, point: Point) -> Point {
        Point::new(
            self.x + point.x * self.scale,
            self.y + point.y * self.scale,
        )
    }

    /// A line width chosen in view pixels, in image pixels.
    pub fn width(&self, view_width: f32) -> f32 {
        if self.scale <= 0.0 {
            view_width
        } else {
            view_width / self.scale
        }
    }
}

/// Which mark a gesture makes, or the eraser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Draw,
    Arrow,
    /// Remove the last mark under the pointer.
    Erase,
}

/// One mark on a picture.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// A freehand line through its points.
    Stroke {
        points: Vec<Point>,
        /// In image pixels.
        width: f32,
        color: [u8; 3],
    },
    /// A straight line from `from` to `to`, clipped at the picture's edge.
    Arrow {
        from: Point,
        to: Point,
        width: f32,
        color: [u8; 3],
    },
}

/// An arrow's actual shape after clipping it to the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrow {
    pub from: Point,
    /// Where the line ends, at the picture's edge at the latest.
    pub tip: Point,
    pub left: Point,
    pub right: Point,
}

/// Clip an arrow so its tip and head stay inside the picture.
pub fn arrow(from: Point, to: Point, width: f32, image_width: u32, image_height: u32) -> Option<Arrow> {
    if image_width == 0 || image_height == 0 {
        return None;
    }
    let (iw, ih) = (image_width as f32, image_height as f32);
    let from = Point::new(from.x.clamp(0.0, iw), from.y.clamp(0.0, ih));
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    if dx == 0.0 && dy == 0.0 {
        return None;
    }
    let fraction = [
        if dx == 0.0 {
            1.0
        } else if dx > 0.0 {
            (iw - from.x) / dx
        } else {
            (0.0 - from.x) / dx
        },
        if dy == 0.0 {
            1.0
        } else if dy > 0.0 {
            (ih - from.y) / dy
        } else {
            (0.0 - from.y) / dy
        },
        1.0,
    ]
    .into_iter()
    .fold(1.0f32, f32::min)
    .max(0.0);
    let length = dx.hypot(dy) * fraction;
    if length < width.max(1.0) {
        return None;
    }
    let tip = Point::new(
        (from.x + dx * fraction).clamp(0.0, iw),
        (from.y + dy * fraction).clamp(0.0, ih),
    );
    let angle = dy.atan2(dx);
    let head = (width * 4.5).min(length * 0.65);
    let at = |angle: f32| {
        Point::new(
            (tip.x - head * angle.cos()).clamp(0.0, iw),
            (tip.y - head * angle.sin()).clamp(0.0, ih),
        )
    };
    Some(Arrow {
        from,
        tip,
        left: at(angle - std::f32::consts::PI / 7.0),
        right: at(angle + std::f32::consts::PI / 7.0),
    })
}

/// Paint the marks into an RGBA buffer of `width * height * 4` bytes.
///
/// Every write is bounded by the picture: a mark whose points are outside it
/// simply does not reach the buffer. A transparent pixel under a mark becomes
/// the mark's colour; the marks are opaque so a screenshot stays legible.
pub fn rasterize(pixels: &mut [u8], width: u32, height: u32, marks: &[Mark]) {
    if width == 0 || height == 0 || pixels.len() < (width as usize) * (height as usize) * 4 {
        return;
    }
    for mark in marks {
        match mark {
            Mark::Stroke {
                points,
                width: stroke_width,
                color,
            } => {
                let radius = (stroke_width / 2.0).max(0.5);
                if points.len() == 1 {
                    line(pixels, width, height, points[0], points[0], radius, *color);
                }
                for pair in points.windows(2) {
                    line(pixels, width, height, pair[0], pair[1], radius, *color);
                }
            }
            Mark::Arrow {
                from,
                to,
                width: stroke_width,
                color,
            } => {
                let Some(shape) = arrow(*from, *to, *stroke_width, width, height) else {
                    continue;
                };
                let radius = (stroke_width / 2.0).max(0.5);
                line(pixels, width, height, shape.from, shape.tip, radius, *color);
                line(pixels, width, height, shape.tip, shape.left, radius, *color);
                line(pixels, width, height, shape.tip, shape.right, radius, *color);
            }
        }
    }
}

/// Whether the pointer is on a mark: within the width of one of its segments,
/// with a few pixels of slack so a thin line is still easy to tap.
pub fn hit(mark: &Mark, point: Point) -> bool {
    let (points, width) = match mark {
        Mark::Stroke { points, width, .. } => (points.as_slice(), *width),
        Mark::Arrow { from, to, width, .. } => {
            let pair = [*from, *to];
            return segment_distance(point, pair[0], pair[1])
                <= (width / 2.0).max(0.5) + 2.0;
        }
    };
    let reach = (width / 2.0).max(0.5) + 2.0;
    match points {
        [] => false,
        [only] => (point.x - only.x).hypot(point.y - only.y) <= reach,
        _ => points
            .windows(2)
            .any(|pair| segment_distance(point, pair[0], pair[1]) <= reach),
    }
}

/// Remove the topmost mark under the pointer. Returns whether one was removed;
/// an eraser tap on empty picture changes nothing.
pub fn erase(marks: &mut Vec<Mark>, point: Point) -> bool {
    if let Some(at) = marks.iter().rposition(|mark| hit(mark, point)) {
        marks.remove(at);
        true
    } else {
        false
    }
}

fn segment_distance(point: Point, from: Point, to: Point) -> f32 {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((point.x - from.x) * dx + (point.y - from.y) * dy) / length).clamp(0.0, 1.0)
    };
    (point.x - (from.x + t * dx)).hypot(point.y - (from.y + t * dy))
}

/// The smallest and largest image pixels a stroke can touch, as a rectangle.
pub fn bounds(mark: &Mark) -> Option<(f32, f32, f32, f32)> {
    let (points, width) = match mark {
        Mark::Stroke { points, width, .. } => (points.clone(), *width),
        Mark::Arrow { from, to, width, .. } => (vec![*from, *to], *width),
    };
    if points.is_empty() {
        return None;
    }
    let radius = (width / 2.0).max(0.5);
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &points {
        left = left.min(p.x);
        top = top.min(p.y);
        right = right.max(p.x);
        bottom = bottom.max(p.y);
    }
    Some((left - radius, top - radius, right + radius, bottom + radius))
}

fn line(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    from: Point,
    to: Point,
    radius: f32,
    color: [u8; 3],
) {
    let (x0, y0) = (from.x.min(to.x) - radius, from.y.min(to.y) - radius);
    let (x1, y1) = (from.x.max(to.x) + radius, from.y.max(to.y) + radius);
    let left = x0.floor().max(0.0) as i64;
    let right = x1.ceil().min(width as f32 - 1.0) as i64;
    let top = y0.floor().max(0.0) as i64;
    let bottom = y1.ceil().min(height as f32 - 1.0) as i64;
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length_squared = dx * dx + dy * dy;
    for y in top..=bottom {
        for x in left..=right {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = if length_squared == 0.0 {
                0.0
            } else {
                (((px - from.x) * dx + (py - from.y) * dy) / length_squared).clamp(0.0, 1.0)
            };
            let nearest = Point::new(from.x + t * dx, from.y + t * dy);
            if (px - nearest.x).hypot(py - nearest.y) <= radius {
                let at = ((y as u32 * width + x as u32) * 4) as usize;
                if at + 3 < pixels.len() {
                    pixels[at] = color[0];
                    pixels[at + 1] = color[1];
                    pixels[at + 2] = color[2];
                    pixels[at + 3] = 255;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed | 1)
        }

        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn f(&mut self, max: f32) -> f32 {
            (self.next() % 10_000) as f32 / 10_000.0 * max
        }
    }

    #[test]
    fn a_point_in_the_letterbox_is_not_on_the_picture() {
        let fitted = fit(200.0, 200.0, 100, 200);
        assert!((fitted.width - 100.0).abs() < 0.01);
        assert!((fitted.x - 50.0).abs() < 0.01);
        assert_eq!(fitted.to_image(100.0, 100.0), Some(Point::new(50.0, 100.0)));
        assert_eq!(fitted.to_image(10.0, 100.0), None);
        assert_eq!(fitted.to_image(190.0, 100.0), None);

        // Any point that maps at all maps inside the picture.
        let mut rng = Rng::new(0x0bad_f00d);
        for _ in 0..2_000 {
            let view_w = 20.0 + rng.f(980.0);
            let view_h = 20.0 + rng.f(980.0);
            let (iw, ih) = (1 + rng.next() % 4_000, 1 + rng.next() % 4_000);
            let fitted = fit(view_w, view_h, iw as u32, ih as u32);
            let x = rng.f(view_w);
            let y = rng.f(view_h);
            if let Some(p) = fitted.to_image(x, y) {
                assert!(p.x >= 0.0 && p.x < iw as f32, "{p:?} of {iw}");
                assert!(p.y >= 0.0 && p.y < ih as f32, "{p:?} of {ih}");
            }
        }
    }

    #[test]
    fn an_arrow_is_clipped_to_the_picture() {
        let mut rng = Rng::new(0xa110_77ee);
        for _ in 0..2_000 {
            let (iw, ih) = (1 + rng.next() % 800, 1 + rng.next() % 800);
            let from = Point::new(rng.f(iw as f32), rng.f(ih as f32));
            let to = Point::new(rng.f(iw as f32 * 2.0), rng.f(ih as f32 * 2.0));
            let width = rng.f(20.0).max(1.0);
            if let Some(shape) = arrow(from, to, width, iw as u32, ih as u32) {
                for p in [shape.from, shape.tip, shape.left, shape.right] {
                    assert!(p.x >= 0.0 && p.x <= iw as f32, "{p:?} of {iw}");
                    assert!(p.y >= 0.0 && p.y <= ih as f32, "{p:?} of {ih}");
                }
            }
        }
        // A click with no drag draws nothing.
        assert_eq!(arrow(Point::new(5.0, 5.0), Point::new(5.0, 5.0), 4.0, 10, 10), None);
    }

    #[test]
    fn rasterizing_nothing_changes_nothing() {
        let mut pixels = vec![7u8; 10 * 10 * 4];
        rasterize(&mut pixels, 10, 10, &[]);
        assert!(pixels.iter().all(|byte| *byte == 7));
    }

    #[test]
    fn a_stroke_changes_only_the_pixels_it_covers() {
        let mut rng = Rng::new(0x51ee_1e55);
        for _ in 0..300 {
            let mut points = Vec::new();
            for _ in 0..2 + rng.next() % 6 {
                points.push(Point::new(rng.f(100.0), rng.f(100.0)));
            }
            let width = 1.0 + rng.f(10.0);
            let mark = Mark::Stroke {
                points: points.clone(),
                width,
                color: [255, 40, 40],
            };
            let (left, top, right, bottom) = bounds(&mark).unwrap();
            let mut pixels = vec![0u8; 100 * 100 * 4];
            rasterize(&mut pixels, 100, 100, &[mark]);
            let mut touched = 0;
            for y in 0..100 {
                for x in 0..100 {
                    let at = ((y * 100 + x) * 4) as usize;
                    if pixels[at] == 255 && pixels[at + 1] == 40 {
                        touched += 1;
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        assert!(
                            px >= left - 1.0 && px <= right + 1.0 && py >= top - 1.0 && py <= bottom + 1.0,
                            "pixel {x},{y} outside the stroke bounds"
                        );
                    }
                }
            }
            assert!(touched > 0, "a stroke of width {width} drew nothing");
        }
    }

    #[test]
    fn an_eraser_removes_the_mark_under_it_and_nothing_else() {
        let mut marks = vec![
            Mark::Stroke {
                points: vec![Point::new(10.0, 10.0), Point::new(90.0, 10.0)],
                width: 4.0,
                color: [1, 2, 3],
            },
            Mark::Arrow {
                from: Point::new(10.0, 50.0),
                to: Point::new(90.0, 50.0),
                width: 4.0,
                color: [1, 2, 3],
            },
        ];
        assert!(hit(&marks[0], Point::new(50.0, 10.0)));
        assert!(!hit(&marks[0], Point::new(50.0, 30.0)));
        assert!(erase(&mut marks, Point::new(50.0, 50.0)));
        assert_eq!(marks.len(), 1);
        assert!(matches!(&marks[0], Mark::Stroke { .. }));
        assert!(!erase(&mut marks, Point::new(500.0, 500.0)));
        assert_eq!(marks.len(), 1);
    }

    #[test]
    fn a_generated_tap_erases_at_most_one_mark() {
        let mut rng = Rng::new(0xe2a5_e000);
        for _ in 0..1_000 {
            let mut marks = Vec::new();
            for _ in 0..rng.next() % 4 {
                let (a, b) = (
                    Point::new(rng.f(200.0) - 50.0, rng.f(200.0) - 50.0),
                    Point::new(rng.f(200.0) - 50.0, rng.f(200.0) - 50.0),
                );
                marks.push(if rng.next() % 2 == 0 {
                    Mark::Stroke {
                        points: vec![a, b],
                        width: 1.0 + rng.f(10.0),
                        color: [0, 0, 0],
                    }
                } else {
                    Mark::Arrow {
                        from: a,
                        to: b,
                        width: 1.0 + rng.f(10.0),
                        color: [0, 0, 0],
                    }
                });
            }
            let point = Point::new(rng.f(300.0) - 100.0, rng.f(300.0) - 100.0);
            let before = marks.len();
            erase(&mut marks, point);
            assert!(
                marks.len() == before || marks.len() + 1 == before,
                "one tap removed {} marks",
                before - marks.len()
            );
        }
    }

    #[test]
    fn an_arrow_paints_its_shaft_and_never_writes_outside() {
        let mut pixels = vec![0u8; 100 * 30 * 4];
        let mark = Mark::Arrow {
            from: Point::new(10.0, 15.0),
            to: Point::new(90.0, 15.0),
            width: 4.0,
            color: [20, 200, 90],
        };
        rasterize(&mut pixels, 100, 30, &[mark]);
        let pixel = |x: usize, y: usize| {
            let at = (y * 100 + x) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        };
        assert_eq!(pixel(50, 15), [20, 200, 90], "the shaft is missing");
        assert_eq!(pixel(95, 29), [0, 0, 0], "a far pixel changed");

        // Points outside the picture (which the UI cannot make) are clipped, not
        // written at a wrapped or negative index.
        let outside = Mark::Arrow {
            from: Point::new(-100.0, -100.0),
            to: Point::new(500.0, 500.0),
            width: 30.0,
            color: [1, 2, 3],
        };
        rasterize(&mut pixels, 100, 30, &[outside]);
        assert_eq!(pixels.len(), 100 * 30 * 4);
    }
}
