// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Compact pixel glyphs for the game interface.

/// Read one pixel from a three-by-five glyph.
///
/// # Panics
///
/// Panics if the row is beyond the glyph or the column exceeds two.
#[must_use]
pub const fn glyph(ch: char, row: usize, col: usize) -> bool {
    // 3x5 font for A-Z, 0-9 and a few punctuation marks.
    let bits: u8 = match ch.to_ascii_uppercase() {
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101][row],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110][row],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011][row],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110][row],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111][row],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100][row],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011][row],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101][row],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111][row],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b010][row],
        'K' => [0b101, 0b110, 0b100, 0b110, 0b101][row],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111][row],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101][row],
        'N' => [0b101, 0b111, 0b111, 0b111, 0b101][row],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010][row],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100][row],
        'Q' => [0b010, 0b101, 0b101, 0b110, 0b011][row],
        'R' => [0b110, 0b101, 0b110, 0b110, 0b101][row],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110][row],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010][row],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111][row],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010][row],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101][row],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101][row],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010][row],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111][row],
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111][row],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111][row],
        '2' => [0b110, 0b001, 0b010, 0b100, 0b111][row],
        '3' => [0b110, 0b001, 0b010, 0b001, 0b110][row],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001][row],
        '5' => [0b111, 0b100, 0b110, 0b001, 0b110][row],
        '6' => [0b011, 0b100, 0b110, 0b101, 0b010][row],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010][row],
        '8' => [0b010, 0b101, 0b010, 0b101, 0b010][row],
        '9' => [0b010, 0b101, 0b011, 0b001, 0b110][row],
        '-' => [0, 0, 0b111, 0, 0][row],
        '?' => [0b110, 0b001, 0b010, 0, 0b010][row],
        '!' => [0b010, 0b010, 0b010, 0, 0b010][row],
        '/' => [0b001, 0b001, 0b010, 0b100, 0b100][row],
        '.' => [0, 0, 0, 0, 0b010][row],
        _ => 0,
    };
    bits & (1 << (2 - col)) != 0
}
