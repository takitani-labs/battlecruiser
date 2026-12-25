//! Lines and blocks that have to meet those of the next cell. A font leaves gaps between rows that are higher than it is.

use gpui::{Bounds, Corners, Edges, Hsla, Pixels, Window, fill, point, px, quad, size};
use std::ops::Range;

/// One for each side of U+2500 to U+257F: left, up, right, down. 1 is light, 2 heavy, 3 double. Nothing for what the font
/// draws well enough: dashes and diagonals. The four arcs are apart.
#[rustfmt::skip]
const ARMS: [u16; 128] = [
    0x1010, 0x2020, 0x0101, 0x0202, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x0011, 0x0021, 0x0012, 0x0022,
    0x1001, 0x2001, 0x1002, 0x2002, 0x0110, 0x0120, 0x0210, 0x0220,
    0x1100, 0x2100, 0x1200, 0x2200, 0x0111, 0x0121, 0x0211, 0x0112,
    0x0212, 0x0221, 0x0122, 0x0222, 0x1101, 0x2101, 0x1201, 0x1102,
    0x1202, 0x2201, 0x2102, 0x2202, 0x1011, 0x2011, 0x1021, 0x2021,
    0x1012, 0x2012, 0x1022, 0x2022, 0x1110, 0x2110, 0x1120, 0x2120,
    0x1210, 0x2210, 0x1220, 0x2220, 0x1111, 0x2111, 0x1121, 0x2121,
    0x1211, 0x1112, 0x1212, 0x2211, 0x1221, 0x2112, 0x1122, 0x2221,
    0x2122, 0x2212, 0x1222, 0x2222, 0x0000, 0x0000, 0x0000, 0x0000,
    0x3030, 0x0303, 0x0031, 0x0013, 0x0033, 0x3001, 0x1003, 0x3003,
    0x0130, 0x0310, 0x0330, 0x3100, 0x1300, 0x3300, 0x0131, 0x0313,
    0x0333, 0x3101, 0x1303, 0x3303, 0x3031, 0x1013, 0x3033, 0x3130,
    0x1310, 0x3330, 0x3131, 0x1313, 0x3333, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x1000, 0x0100, 0x0010, 0x0001,
    0x2000, 0x0200, 0x0020, 0x0002, 0x1020, 0x0102, 0x2010, 0x0201,
];

/// In whole dots of the screen, from the corner of the cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Rect {
    pub x: Range<i32>,
    pub y: Range<i32>,
}

/// A character that is made of rectangles, or of the corner of one.
#[derive(Debug, PartialEq)]
pub enum Shape {
    /// With how much of the ink.
    Rects(Vec<Rect>, f32),
    /// Rounded at that corner: top left, top right, bottom right, bottom left.
    Arc(usize, Rect),
}

/// Whether the character fills its cell, so that its colour is part of a picture and not of a text.
pub fn is_picture(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}')
}

/// Whether `paint` knows it, and not only the font.
pub fn is_drawn(c: char) -> bool {
    match c {
        '\u{256d}'..='\u{2570}' | '\u{2580}'..='\u{259f}' => true,
        _ => arms(c) > 0,
    }
}

/// Whether several beside each other are one wide one.
pub fn is_level(c: char) -> bool {
    match c {
        '\u{2580}'..='\u{2588}' | '\u{2591}'..='\u{2594}' => true,
        _ => matches!(arms(c), 0x1010 | 0x2020 | 0x3030),
    }
}

fn arms(c: char) -> u16 {
    let at = (c as usize).checked_sub(0x2500);
    at.and_then(|at| ARMS.get(at)).map_or(0, |arms| *arms)
}

/// `line` is the width of a light one. The cell is `width` by `height`.
pub fn shape(c: char, width: i32, height: i32, line: i32) -> Option<Shape> {
    let rect = |x, y| Rect { x, y };
    let (all_x, all_y) = (0..width, 0..height);
    let part = |all: i32, eighths: i32| (all * eighths + 4) / 8;
    let one = |x, y| Some(Shape::Rects(vec![rect(x, y)], 1.));
    let n = c as i32;
    match c {
        // Down and right, down and left, up and left, up and right.
        '\u{256d}'..='\u{2570}' => {
            let (x, y) = ((width - line) / 2, (height - line) / 2);
            let (right, down) = (matches!(c, '╭' | '╰'), matches!(c, '╭' | '╮'));
            let x = if right { x..width } else { 0..x + line };
            let y = if down { y..height } else { 0..y + line };
            Some(Shape::Arc((n - 0x256d) as usize, rect(x, y)))
        }
        '\u{2500}'..='\u{257f}' if arms(c) > 0 => {
            Some(Shape::Rects(strokes(arms(c), width, height, line), 1.))
        }
        '\u{2580}' => one(all_x, 0..part(height, 4)),
        '\u{2581}'..='\u{2588}' => one(all_x, part(height, 0x2588 - n)..height),
        '\u{2589}'..='\u{258f}' => one(0..part(width, 0x2590 - n), all_y),
        '\u{2590}' => one(part(width, 4)..width, all_y),
        '\u{2591}'..='\u{2593}' => {
            let ink = (n - 0x2590) as f32 / 4.;
            Some(Shape::Rects(vec![rect(all_x, all_y)], ink))
        }
        '\u{2594}' => one(all_x, 0..part(height, 1)),
        '\u{2595}' => one(part(width, 7)..width, all_y),
        '\u{2596}'..='\u{259f}' => {
            // Which quarters: upper left, upper right, lower left, lower right.
            let quarters = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(n - 0x2596) as usize];
            let (x, y) = (part(width, 4), part(height, 4));
            let all = [
                (0..x, 0..y),
                (x..width, 0..y),
                (0..x, y..height),
                (x..width, y..height),
            ];
            let all = all.into_iter().enumerate();
            let all = all.filter(|(i, _)| quarters >> i & 1 == 1);
            Some(Shape::Rects(
                all.map(|(_, (x, y))| rect(x, y)).collect(),
                1.,
            ))
        }
        _ => None,
    }
}

fn strokes(arms: u16, width: i32, height: i32, line: i32) -> Vec<Rect> {
    let arm = |side: usize| i32::from(arms >> (12 - 4 * side) & 0xf);
    let thick = |arm: i32| if arm == 2 { 2 * line } else { line };
    let mut all = vec![];
    for side in 0..4 {
        let level = side % 2 == 0;
        let (long, wide) = if level {
            (width, height)
        } else {
            (height, width)
        };
        let (middle, center) = ((long - line) / 2, (wide - thick(arm(side))) / 2);
        // The two lines of a double lie on either side of where a light one is.
        let lanes: &[i32] = match arm(side) {
            0 => continue,
            3 => &[-line, line],
            _ => &[0],
        };
        let goes_on = arm((side + 2) % 4) > 0;
        let beside = if level {
            [arm(1), arm(3)]
        } else {
            [arm(0), arm(2)]
        };
        let across = thick(beside[0].max(beside[1]));
        let is_through = arm(side) == arm((side + 2) % 4) && !beside.contains(&3);
        if is_through && side > 1 {
            continue;
        }
        for lane in lanes {
            let near = beside[usize::from(*lane > 0)] == 3;
            let doubles = beside.iter().filter(|arm| **arm == 3).count();
            // What it has to meet in the middle, from the first dot to the last.
            let meets = if (*lane != 0 && near) || (*lane == 0 && doubles == 2 && !goes_on) {
                middle + line..middle
            } else if doubles > 0 && !goes_on {
                middle - line..middle + 2 * line
            } else if goes_on || doubles > 0 {
                middle..middle + line
            } else {
                (long - across) / 2..(long - across) / 2 + across
            };
            let along = if is_through {
                0..long
            } else if side < 2 {
                0..meets.end
            } else {
                meets.start..long
            };
            let lane = center + lane..center + lane + thick(arm(side));
            let (x, y) = if level { (along, lane) } else { (lane, along) };
            all.push(Rect { x, y });
        }
    }
    all
}

pub fn paint(c: char, cell: Bounds<Pixels>, ink: Hsla, window: &mut Window) {
    let scale = window.scale_factor();
    let dots = |length: Pixels| (f32::from(length) * scale).round() as i32;
    let (left, top) = (dots(cell.left()), dots(cell.top()));
    let (width, height) = (dots(cell.right()) - left, dots(cell.bottom()) - top);
    let line = (scale.round() as i32).max(1);
    let Some(shape) = shape(c, width, height, line) else {
        return;
    };
    let place = |rect: &Rect| {
        let at = |dot: i32| px(dot as f32 / scale);
        let origin = point(at(left + rect.x.start), at(top + rect.y.start));
        Bounds::new(
            origin,
            size(at(rect.x.len() as i32), at(rect.y.len() as i32)),
        )
    };
    match shape {
        Shape::Rects(rects, much) => {
            for rect in &rects {
                window.paint_quad(fill(place(rect), ink.opacity(much)));
            }
        }
        Shape::Arc(corner, rect) => {
            let bounds = place(&rect);
            let radius = bounds.size.width.min(bounds.size.height);
            let line = px(line as f32 / scale);
            let (mut corners, mut edges) = (Corners::default(), Edges::default());
            let (x, y) = match corner {
                0 => (&mut edges.left, &mut edges.top),
                1 => (&mut edges.right, &mut edges.top),
                2 => (&mut edges.right, &mut edges.bottom),
                _ => (&mut edges.left, &mut edges.bottom),
            };
            (*x, *y) = (line, line);
            *match corner {
                0 => &mut corners.top_left,
                1 => &mut corners.top_right,
                2 => &mut corners.bottom_right,
                _ => &mut corners.bottom_left,
            } = radius;
            let clear = gpui::transparent_black();
            window.paint_quad(quad(bounds, corners, clear, edges, ink, Default::default()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(c: char) -> Vec<String> {
        let Some(Shape::Rects(rects, _)) = shape(c, 7, 9, 1) else {
            panic!("{c} is not made of rectangles");
        };
        let ink = |x, y| rects.iter().any(|r| r.x.contains(&x) && r.y.contains(&y));
        let row = |y| (0..7).map(|x| if ink(x, y) { '#' } else { '.' }).collect();
        (0..9).map(row).collect()
    }

    #[test]
    fn lines_meet_in_the_middle() {
        for (c, rows) in [
            (
                '┌',
                [
                    ".......", ".......", ".......", ".......", "...####", "...#...", "...#...",
                    "...#...", "...#...",
                ],
            ),
            (
                '┻',
                [
                    "..##...", "..##...", "..##...", "#######", "#######", ".......", ".......",
                    ".......", ".......",
                ],
            ),
            (
                '╔',
                [
                    ".......", ".......", ".......", "..#####", "..#....", "..#.###", "..#.#..",
                    "..#.#..", "..#.#..",
                ],
            ),
            (
                '╬',
                [
                    "..#.#..", "..#.#..", "..#.#..", "###.###", ".......", "###.###", "..#.#..",
                    "..#.#..", "..#.#..",
                ],
            ),
            (
                '╢',
                [
                    "..#.#..", "..#.#..", "..#.#..", "..#.#..", "###.#..", "..#.#..", "..#.#..",
                    "..#.#..", "..#.#..",
                ],
            ),
            (
                '╖',
                [
                    ".......", ".......", ".......", ".......", "#####..", "..#.#..", "..#.#..",
                    "..#.#..", "..#.#..",
                ],
            ),
            (
                '╤',
                [
                    ".......", ".......", ".......", "#######", ".......", "#######", "...#...",
                    "...#...", "...#...",
                ],
            ),
        ] {
            assert_eq!(drawn(c), rows, "{c}");
        }
    }

    #[test]
    fn a_line_reaches_the_next_cell_and_only_where_it_goes() {
        for (i, arms) in ARMS.iter().enumerate().filter(|(_, arms)| **arms > 0) {
            let c = char::from_u32(0x2500 + i as u32).unwrap();
            let rows = drawn(c);
            let column = |x| -> String { rows.iter().map(|row| &row[x..=x]).collect() };
            for (side, edge) in [column(0), rows[0].clone(), column(6), rows[8].clone()]
                .iter()
                .enumerate()
            {
                // The same dots for every character, so that any two of them meet.
                let lines = match side % 2 {
                    0 => ["....#....", "...##....", "...#.#..."],
                    _ => ["...#...", "..##...", "..#.#.."],
                };
                let expected = match arms >> (12 - 4 * side) & 0xf {
                    0 => ".".repeat(edge.len()),
                    arm => lines[arm as usize - 1].into(),
                };
                assert_eq!(*edge, expected, "side {side} of {c}");
            }
        }
    }

    #[test]
    fn a_line_through_a_cell_is_one_piece() {
        for (c, pieces) in [
            ('─', 1),
            ('┃', 1),
            ('═', 2),
            ('┼', 2),
            ('┤', 2),
            ('█', 1),
            ('╬', 8),
        ] {
            let Some(Shape::Rects(rects, _)) = shape(c, 7, 9, 1) else {
                panic!()
            };
            assert_eq!(rects.len(), pieces, "{c}");
        }
        // Several of those that fill the width are one that is as wide.
        for c in ('\u{2500}'..='\u{259f}').filter(|c| is_level(*c)) {
            let Some(Shape::Rects(rects, _)) = shape(c, 70, 9, 1) else {
                panic!()
            };
            assert!(rects.iter().all(|rect| rect.x == (0..70)), "{c}");
        }
        for c in '\u{2400}'..='\u{2700}' {
            assert_eq!(is_drawn(c), shape(c, 7, 9, 1).is_some(), "{c}");
        }
    }

    #[test]
    fn blocks_fill_their_part() {
        let dots = |c| drawn(c).concat().matches('#').count();
        assert_eq!(['█', '▀', '▄', '▌', '▐'].map(dots), [63, 35, 28, 36, 27]);
        assert_eq!(['▖', '▗', '▘', '▝'].map(dots), [16, 12, 20, 15]);
        assert_eq!(['▙', '▛', '▜', '▟'].map(dots), [48, 51, 47, 43]);
        assert_eq!(['▚', '▞'].map(dots), [32, 31]);
        for c in '\u{2580}'..='\u{259f}' {
            assert!(shape(c, 7, 18, 1).is_some(), "{c}");
        }
    }
}
