//! Renders the tray icon: a coloured rounded square with the percentage on it.
//! Uses a built-in 3x5 pixel font so no font or image dependency is needed.

pub const SIZE: u32 = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Unknown,
    Ok,
    Warn,
    Crit,
}

impl Level {
    fn rgb(self) -> [u8; 3] {
        match self {
            Level::Unknown => [0x6b, 0x6b, 0x70],
            Level::Ok => [0x2e, 0x9e, 0x5b],
            Level::Warn => [0xd9, 0x8a, 0x00],
            Level::Crit => [0xd2, 0x3b, 0x3b],
        }
    }
}

/// Rows of a 3x5 glyph, most significant bit on the left.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        _ => [0; 5],
    }
}

fn in_rounded_square(x: i32, y: i32, size: i32, radius: i32) -> bool {
    let cx = x.clamp(radius, size - 1 - radius);
    let cy = y.clamp(radius, size - 1 - radius);
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= radius * radius
}

/// Returns `SIZE` x `SIZE` RGBA pixels. `text` may be up to three characters.
pub fn render(text: &str, level: Level) -> Vec<u8> {
    let size = SIZE as i32;
    let [r, g, b] = level.rgb();
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];

    for y in 0..size {
        for x in 0..size {
            if in_rounded_square(x, y, size, 6) {
                let i = ((y * size + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }

    let chars: Vec<char> = text.chars().take(3).collect();
    let n = chars.len() as i32;
    if n == 0 {
        return px;
    }
    let scale = if n >= 3 { 3 } else { 4 };
    let gap = 2;
    let width = n * 3 * scale + (n - 1) * gap;
    let height = 5 * scale;
    let x0 = (size - width) / 2;
    let y0 = (size - height) / 2;

    for (ci, c) in chars.iter().enumerate() {
        let rows = glyph(*c);
        let gx = x0 + ci as i32 * (3 * scale + gap);
        for (ry, row) in rows.iter().enumerate() {
            for rx in 0..3 {
                if row & (0b100 >> rx) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let x = gx + rx * scale + sx;
                        let y = y0 + ry as i32 * scale + sy;
                        if (0..size).contains(&x) && (0..size).contains(&y) {
                            let i = ((y * size + x) * 4) as usize;
                            px[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                        }
                    }
                }
            }
        }
    }
    px
}

/// A monochrome gauge (three rising bars) for the macOS menu bar, where icons
/// are black-on-transparent "templates" that the system tints, and the figure
/// is shown as text beside the icon.
pub fn render_template() -> Vec<u8> {
    let size = SIZE as i32;
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    // (left edge, top edge) of each bar; all are 6 wide and end at y = 26.
    for (left, top) in [(5, 18), (13, 12), (21, 6)] {
        for y in top..26 {
            for x in left..left + 6 {
                if (0..size).contains(&x) && (0..size).contains(&y) {
                    let i = ((y * size + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_icon_is_black_on_transparent() {
        let px = render_template();
        assert_eq!(px.len(), (SIZE * SIZE * 4) as usize);
        assert!(px.chunks(4).all(|p| p == [0, 0, 0, 255] || p == [0, 0, 0, 0]));
        assert!(px.chunks(4).any(|p| p[3] == 255));
    }

    #[test]
    fn buffer_has_expected_size_and_text_pixels() {
        for text in ["7", "42", "100", "--"] {
            let px = render(text, Level::Ok);
            assert_eq!(px.len(), (SIZE * SIZE * 4) as usize);
            let white = px.chunks(4).filter(|p| p == &[255, 255, 255, 255]).count();
            assert!(white > 0, "no glyph pixels for {text}");
        }
    }

    #[test]
    fn corners_are_transparent() {
        let px = render("1", Level::Crit);
        assert_eq!(px[3], 0);
    }
}
