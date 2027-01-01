//! Eye breaks: every 20 minutes, 20 seconds of looking far away.

/// Seconds of black, and the number of dots.
pub const BREAK: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: i32,
    pub y: i32,
    pub r: i32,
}

/// A row that winds into the distance, for a screen of this size in pixels. The first is the nearest.
pub fn dots(w: i32, h: i32) -> [Dot; BREAK as usize] {
    // Drawn in a field 520 wide and 250 high, which is placed in the lower half of the screen.
    let s = 1.3 * w.min(h) as f32 / 1080.0;
    let (left, top) = (w as f32 / 2.0 - 260.0 * s, h as f32 * 0.77 - 250.0 * s);
    let (mut y, mut near) = (236.0, 1.0_f32);
    std::array::from_fn(|i| {
        let last = i + 1 == BREAK as usize;
        let x = 260.0 + 110.0 * (i as f32 * 0.42).sin() * near;
        let (up, r) = if last { (6.0, 3.0) } else { (0.0, 7.5 * near) };
        let dot = Dot {
            x: (left + x * s).round() as i32,
            y: (top + (y - up) * s).round() as i32,
            r: ((r * s).round() as i32).max(2),
        };
        y -= 26.0 * near;
        near *= 0.9;
        dot
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dots_run_into_the_distance_and_stay_inside() {
        for (w, h) in [(1920, 1080), (3840, 2160), (1366, 768), (1080, 1920), (3440, 1440)] {
            let all = dots(w, h);
            assert!(all.iter().all(|d| d.x - d.r > 0 && d.x + d.r < w), "{w}x{h}");
            // Above is the text, below the line about the sound.
            assert!(all.iter().all(|d| d.y - d.r > h * 46 / 100 && d.y + d.r < h * 78 / 100), "{w}x{h}");
            assert!(all.windows(2).all(|d| d[1].y < d[0].y), "{w}x{h}");
            // The last one is the goal, and its size is its own.
            assert!(all[..19].windows(2).all(|d| d[1].r <= d[0].r), "{w}x{h}");
            assert!(all.iter().all(|d| d.r >= 2), "{w}x{h}");
        }
    }
}
