//! Detect a mapped window whose client area still shows only a clear color.
//! A ready frame is still evidence for a reviewer, never visual approval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Surface {
    id: u32,
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Surface {
    pub(crate) fn visible(
        id: u32,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        screen: (u16, u16),
    ) -> Option<Self> {
        fn clip(at: i16, extent: u16, limit: u16) -> (usize, usize) {
            let bound = |p: i32| p.clamp(0, i32::from(limit)) as usize;
            (
                bound(i32::from(at)),
                bound(i32::from(at) + i32::from(extent)),
            )
        }
        let (left, right) = clip(x, w, screen.0);
        let (top, bottom) = clip(y, h, screen.1);
        (right - left >= 320 && bottom - top >= 180).then_some(Self {
            id,
            left,
            top,
            right,
            bottom,
        })
    }

    /// Count variation *inside* a window, ignoring the desktop, frame,
    /// pixel padding and small differences caused by dithering.
    pub(crate) fn painted(&self, bgra: &[u8], stride: usize) -> bool {
        let inset = 6;
        let Some(row_bytes) = stride.checked_mul(4) else {
            return false;
        };
        if row_bytes == 0 || stride < self.right || bgra.len() / row_bytes < self.bottom {
            return false;
        }

        // Xvfb can already show letterboxing around an otherwise blank
        // render target. Trim matching, nearly uniform bars at opposite
        // edges. Preserve genuine scenes such as two different solid halves.
        use std::ops::Range;
        fn trim(
            mut axis: Range<usize>,
            cross: Range<usize>,
            pixel: impl Fn(usize, usize) -> [u8; 3],
        ) -> Range<usize> {
            if axis.is_empty() || cross.is_empty() {
                return 0..0;
            }
            let reference = pixel(axis.start, cross.start + cross.len() / 2);
            let flat = |line| {
                cross.clone().all(|across| {
                    let color = pixel(line, across);
                    (0..3).all(|c| color[c].abs_diff(reference[c]) < 8)
                })
            };
            let original = axis.clone();
            if flat(axis.start) && flat(axis.end - 1) {
                while !axis.is_empty() && flat(axis.start) {
                    axis.start += 1;
                }
                while !axis.is_empty() && flat(axis.end - 1) {
                    axis.end -= 1;
                }
            }
            // A small subject on a solid canvas should retain its background.
            if !axis.is_empty() && axis.len() < original.len() / 2 {
                original
            } else {
                axis
            }
        }
        let pixel = |x: usize, y: usize| {
            let at = y * row_bytes + 4 * x;
            [bgra[at], bgra[at + 1], bgra[at + 2]]
        };
        let cols = self.left + inset..self.right - inset;
        let rows = trim(
            self.top + inset..self.bottom - inset,
            cols.clone(),
            |y, x| pixel(x, y),
        );
        // Pillars can hide horizontal bars during the first scan.
        let full_width = cols.len();
        let cols = trim(cols, rows.clone(), pixel);
        let rows = if cols.len() != full_width {
            trim(rows, cols.clone(), |y, x| pixel(x, y))
        } else {
            rows
        };
        if cols.len() < 16 || rows.len() < 16 {
            return false;
        }
        let mut bins = [[0usize; 256]; 3];
        for y in rows {
            let row = &bgra[y * row_bytes..(y + 1) * row_bytes];
            for p in row[4 * cols.start..4 * cols.end].as_chunks::<4>().0 {
                for c in 0..3 {
                    bins[c][p[c] as usize] += 1;
                }
            }
        }
        // Require two separated intensity ranges with enough support. One
        // accent pixel, a noisy border or an X cursor cannot make a frame.
        bins.iter().any(|channel| {
            let mut sum = 0;
            for (i, n) in channel.iter().enumerate().take(240) {
                sum += n;
                if sum >= 256 {
                    return channel[i + 16..].iter().sum::<usize>() >= 256;
                }
            }
            false
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_visible_area_before_checking_size() {
        assert!(Surface::visible(1, -1, 0, 320, 300, (1024, 640)).is_none());
        assert!(Surface::visible(1, 0, 461, 400, 300, (1024, 640)).is_none());
        assert!(Surface::visible(1, i16::MAX, 0, u16::MAX, 300, (1024, 640)).is_none());
        assert!(Surface::visible(1, -400, -200, 720, 380, (1024, 640)).is_some());
    }
    #[test]
    fn reject_clear_frames_with_matching_bars_but_keep_two_tone_scenes() {
        let window = Surface::visible(1, 112, 80, 800, 480, (1024, 640)).unwrap();
        let mut frame = vec![0u8; 1024 * 640 * 4];
        let mut draw = |pixel: &dyn Fn(usize, usize) -> [u8; 3]| {
            for y in 0..480 {
                for x in 0..800 {
                    let off = 4 * ((80 + y) * 1024 + 112 + x);
                    frame[off..off + 3].copy_from_slice(&pixel(x, y));
                }
            }
            window.painted(&frame, 1024)
        };
        let clear = [200, 184, 22];
        let border = [77, 77, 77];
        // Recreate a 640x384 viewport surrounded by horizontal gray bars
        // inside a wider 800x480 window with black sides.
        assert!(!draw(&|x, y| if !(80..720).contains(&x) {
            [0; 3]
        } else if !(48..432).contains(&y) {
            border
        } else {
            clear
        }));
        assert!(!draw(&|_, y| if (48..432).contains(&y) {
            clear
        } else {
            border
        }));
        assert!(!draw(&|x, _| if (81..720).contains(&x) {
            clear
        } else {
            border
        }));
        assert!(!draw(
            &|x, y| if (81..720).contains(&x) && (48..432).contains(&y) {
                clear
            } else {
                border
            }
        ));
        assert!(draw(
            &|x, y| if (400..420).contains(&x) && (300..321).contains(&y) {
                border
            } else {
                clear
            }
        ));
        assert!(draw(&|_, y| if y < 240 { clear } else { border }));
        assert!(draw(&|x, _| if x < 400 { border } else { clear }));
        assert!(draw(&|x, y| if !(48..432).contains(&y) {
            border
        } else if (75..150).contains(&x) && (88..103).contains(&y) {
            [255; 3]
        } else {
            clear
        }));
    }

    #[test]
    fn wait_for_scene_inside_the_client() {
        let mut frame = vec![0u8; 1024 * 640 * 4];
        let window = Surface::visible(1, 112, 80, 800, 480, (1024, 640)).unwrap();
        let pixel = |x: usize, y: usize| 4 * (1024 * y + x);
        for y in 80..560 {
            for x in 112..912 {
                let at = pixel(x, y);
                frame[at..at + 4].copy_from_slice(&[36, 36, 36 + (x % 3) as u8, (y % 256) as u8]);
            }
        }
        frame[pixel(200, 200)] = 255;
        assert!(!window.painted(&frame, 1024));
        assert!(!window.painted(&frame[..100], 1024));
        for y in 300..500 {
            for x in 180..900 {
                frame[pixel(x, y) + 2] = 210;
            }
        }
        assert!(window.painted(&frame, 1024));
    }
}
