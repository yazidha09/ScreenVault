//! Plain rectangle arithmetic for the capture overlay, kept apart so that it can be tested.

/// Pixels from `left`/`top` up to but excluding `right`/`bottom`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self { left, top, right: left + width, bottom: top + height }
    }
    /// The area dragged between two pixels, including both.
    pub fn between(a: (i32, i32), b: (i32, i32)) -> Self {
        Self { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0) + 1, bottom: a.1.max(b.1) + 1 }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        Rect {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.min(o.right),
            bottom: self.bottom.min(o.bottom),
        }
    }
    /// Smallest rectangle around both; empty ones do not count.
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
    pub fn grow(&self, by: i32) -> Rect {
        Rect { left: self.left - by, top: self.top - by, right: self.right + by, bottom: self.bottom + by }
    }
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect { left: self.left + dx, top: self.top + dy, right: self.right + dx, bottom: self.bottom + dy }
    }
}

/// Places a box of `size` beside the pointer, on whichever side has room on this screen.
pub fn beside(point: (i32, i32), size: (i32, i32), gap: i32, screen: &Rect) -> Rect {
    let place = |at: i32, len: i32, low: i32, high: i32| {
        let after = at + gap;
        if after + len <= high { after } else { (at - gap - len).max(low) }
    };
    let x = place(point.0, size.0, screen.left, screen.right);
    let y = place(point.1, size.1, screen.top, screen.bottom);
    Rect::new(x, y, size.0, size.1)
}

/// Places the size label above the selection, or inside it when there is no room above.
pub fn label_for(selection: &Rect, size: (i32, i32), gap: i32, screen: &Rect) -> Rect {
    let above = selection.top - gap - size.1;
    let y = if above >= screen.top { above } else { selection.top.max(screen.top) + gap };
    let x = selection.left.max(screen.left).min(screen.right - size.0);
    Rect::new(x, y, size.0, size.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { left: -1920, top: 0, right: 0, bottom: 1080 };

    #[test]
    fn dragging_works_in_every_direction() {
        let want = Rect { left: 10, top: 20, right: 31, bottom: 41 };
        assert_eq!(Rect::between((10, 20), (30, 40)), want);
        assert_eq!(Rect::between((30, 40), (10, 20)), want);
        assert_eq!(Rect::between((30, 20), (10, 40)), want);
        assert_eq!((want.width(), want.height()), (21, 21), "both end pixels are included");
    }

    #[test]
    fn unions_ignore_empty_rectangles() {
        let a = Rect::new(5, 5, 10, 10);
        assert_eq!(a.union(&Rect::default()), a);
        assert_eq!(Rect::default().union(&a), a);
        assert_eq!(a.union(&Rect::new(0, 20, 1, 1)), Rect { left: 0, top: 5, right: 15, bottom: 21 });
        assert!(a.intersect(&Rect::new(100, 100, 5, 5)).is_empty());
    }

    #[test]
    fn floating_boxes_stay_on_their_screen() {
        for p in [(-1920, 0), (-1, 0), (-1920, 1079), (-1, 1079), (-900, 500)] {
            let b = beside(p, (150, 180), 20, &SCREEN);
            assert_eq!(b.intersect(&SCREEN), b, "{p:?}");
            assert!(!b.contains(p), "must not cover the pointer");
        }
        for s in [Rect::new(-1920, 0, 1920, 1080), Rect::new(-30, 500, 30, 30), Rect::new(-1920, 3, 5, 5)] {
            let l = label_for(&s, (110, 26), 6, &SCREEN);
            assert_eq!(l.intersect(&SCREEN), l, "{s:?}");
        }
    }
}
