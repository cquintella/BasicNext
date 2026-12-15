// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Pure, safe console color quantization (ANSI 16/256/24-bit) and bounded
//! shadow screen storage shared by `bni` and `bnc`.

use std::io::{self, Write};

pub const MAX_RGB_COLOR: u32 = 0x00FF_FFFF;
pub const TRUECOLOR_COUNT: i32 = 16_777_216;
pub const MAX_SHADOW_CELLS: usize = 1_000_000;

fn rgb_distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let dr = i32::from(a.0) - i32::from(b.0);
    let dg = i32::from(a.1) - i32::from(b.1);
    let db = i32::from(a.2) - i32::from(b.2);
    u32::try_from(dr * dr + dg * dg + db * db).unwrap_or(u32::MAX)
}

#[must_use]
pub fn nearest_ansi16(r: u8, g: u8, b: u8, foreground: bool) -> u8 {
    const PALETTE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let mut best_idx = 0_usize;
    let mut best_dist = u32::MAX;
    for (idx, entry) in PALETTE.iter().enumerate() {
        let dist = rgb_distance((r, g, b), *entry);
        if dist < best_dist {
            best_dist = dist;
            best_idx = idx;
        }
    }
    let base = if best_idx < 8 {
        if foreground { 30 } else { 40 }
    } else if foreground {
        90
    } else {
        100
    };
    base + u8::try_from(best_idx % 8).unwrap_or(0)
}

const fn nearest_cube_axis(v: u8) -> usize {
    if v < 48 {
        0
    } else if v <= 115 {
        1
    } else if v <= 155 {
        2
    } else if v <= 195 {
        3
    } else if v <= 235 {
        4
    } else {
        5
    }
}

/// Exact $O(1)$ projection of an sRGB triple onto the 256-color xterm palette
/// (6x6x6 cube indices 16..=231 vs 24-level grayscale ramp 232..=255).
#[must_use]
pub fn nearest_ansi256(r: u8, g: u8, b: u8) -> u8 {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let ri = nearest_cube_axis(r);
    let gi = nearest_cube_axis(g);
    let bi = nearest_cube_axis(b);
    let mut best_idx = u8::try_from(16 + ri * 36 + gi * 6 + bi).unwrap_or(16);
    let mut best_dist = rgb_distance((r, g, b), (CUBE[ri], CUBE[gi], CUBE[bi]));

    let mean = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let center = if mean <= 8 {
        0_u8
    } else {
        u8::try_from(((mean - 8) / 10).min(23)).unwrap_or(23)
    };
    let start = center.saturating_sub(1);
    let end = (center + 1).min(23);
    for gray in start..=end {
        let v = 8 + gray * 10;
        let dist = rgb_distance((r, g, b), (v, v, v));
        if dist < best_dist {
            best_dist = dist;
            best_idx = 232 + gray;
        }
    }
    best_idx
}

/// Writes an ANSI SGR foreground or background escape sequence directly into `out`
/// without intermediate heap allocation. Returns `Ok(true)` when a sequence was emitted.
///
/// # Errors
///
/// Returns any underlying I/O error from `out`.
pub fn write_sgr_color(
    out: &mut dyn Write,
    rgb: u32,
    foreground: bool,
    max_colors: i32,
) -> io::Result<bool> {
    if max_colors <= 0 {
        return Ok(false);
    }
    let r = u8::try_from((rgb >> 16) & 0xFF).unwrap_or(0);
    let g = u8::try_from((rgb >> 8) & 0xFF).unwrap_or(0);
    let b = u8::try_from(rgb & 0xFF).unwrap_or(0);
    let layer = if foreground { 38 } else { 48 };
    if max_colors >= TRUECOLOR_COUNT {
        write!(out, "\x1b[{layer};2;{r};{g};{b}m")?;
    } else if max_colors >= 256 {
        let idx = nearest_ansi256(r, g, b);
        write!(out, "\x1b[{layer};5;{idx}m")?;
    } else {
        let code = nearest_ansi16(r, g, b, foreground);
        write!(out, "\x1b[{code}m")?;
    }
    Ok(true)
}

/// Failure resizing [`ShadowScreen`] beyond [`MAX_SHADOW_CELLS`] or on OOM.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShadowResizeError;

/// Bounded process-local shadow screen grid preserving written characters across
/// `PrintAt` and clearing them on `Cls`.
#[derive(Debug, Default)]
pub struct ShadowScreen {
    cols: usize,
    rows: usize,
    cells: Vec<char>,
}

impl ShadowScreen {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cols: 0,
            rows: 0,
            cells: Vec::new(),
        }
    }

    /// Resizes the shadow grid while preserving the intersecting top-left region.
    ///
    /// # Errors
    ///
    /// Returns [`ShadowResizeError`] if `cols * rows` exceeds [`MAX_SHADOW_CELLS`]
    /// or allocation fails.
    pub fn resize_preserving(&mut self, cols: usize, rows: usize) -> Result<(), ShadowResizeError> {
        if cols == 0 || rows == 0 {
            self.cols = 0;
            self.rows = 0;
            self.cells.clear();
            return Ok(());
        }
        let total = cols
            .checked_mul(rows)
            .filter(|&n| n <= MAX_SHADOW_CELLS)
            .ok_or(ShadowResizeError)?;
        if self.cols == cols && self.rows == rows {
            return Ok(());
        }
        let mut next = Vec::new();
        next.try_reserve_exact(total)
            .map_err(|_| ShadowResizeError)?;
        next.resize(total, ' ');
        let copy_rows = self.rows.min(rows);
        let copy_cols = self.cols.min(cols);
        for row in 0..copy_rows {
            let src_start = row * self.cols;
            let dst_start = row * cols;
            next[dst_start..dst_start + copy_cols]
                .copy_from_slice(&self.cells[src_start..src_start + copy_cols]);
        }
        self.cols = cols;
        self.rows = rows;
        self.cells = next;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.cells.fill(' ');
    }

    pub fn write_at(&mut self, column: usize, row: usize, text: &str) {
        if column == 0 || row == 0 {
            return;
        }
        let row_idx = row - 1;
        if row_idx >= self.rows {
            return;
        }
        for (col_idx, ch) in (column - 1..).zip(text.chars()) {
            if col_idx >= self.cols {
                break;
            }
            self.cells[row_idx * self.cols + col_idx] = ch;
        }
    }

    #[must_use]
    pub fn read_at(&self, column: usize, row: usize) -> char {
        if column == 0 || row == 0 {
            return ' ';
        }
        let row_idx = row - 1;
        let col_idx = column - 1;
        if row_idx < self.rows && col_idx < self.cols {
            self.cells[row_idx * self.cols + col_idx]
        } else {
            ' '
        }
    }
}
