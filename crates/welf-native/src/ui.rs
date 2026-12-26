// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Desktop menus and interaction prompts drawn at presentation resolution.

use std::collections::BTreeMap;
use std::path::PathBuf;

use fontdue::{Font, FontSettings, Metrics};
use welf_assets::{DataSet, Image};
use welf_core::game::{Game, GameState, MenuAction, MenuView};
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};
use welf_render::{Interface, MenuArt, glyph};

/// Heading and selected-control accent.
const ACCENT: [u8; 3] = [127, 245, 224];
/// Primary menu text.
const TEXT: [u8; 3] = [220, 234, 232];
/// Secondary instructions.
const MUTED: [u8; 3] = [175, 200, 202];
/// Panel and prompt background.
const PANEL: [u8; 3] = [8, 21, 27];

/// A rectangle in framebuffer pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: usize,
    /// Top edge.
    pub y: usize,
    /// Horizontal extent.
    pub width: usize,
    /// Vertical extent.
    pub height: usize,
}

impl Rect {
    /// Project a logical game rectangle to this viewport.
    const fn relative(self, x: usize, y: usize, width: usize, height: usize) -> Self {
        let left = self.width * x / VIEW_WIDTH as usize;
        let top = self.height * y / VIEW_HEIGHT as usize;
        Self {
            x: self.x + left,
            y: self.y + top,
            width: self.width * (x + width) / VIEW_WIDTH as usize - left,
            height: self.height * (y + height) / VIEW_HEIGHT as usize - top,
        }
    }

    /// Check whether a pointer is within this rectangle.
    const fn contains(self, (x, y): (f32, f32)) -> bool {
        x >= self.x as f32
            && x < (self.x + self.width) as f32
            && y >= self.y as f32
            && y < (self.y + self.height) as f32
    }
}

/// Viewport and its destination window framebuffer.
pub struct Surface<'a> {
    /// Destination RGB pixels in row-major order.
    pub pixels: &'a mut [u32],
    /// Window width in pixels.
    pub stride: usize,
    /// Game area inside the window.
    pub viewport: Rect,
}

impl Surface<'_> {
    /// Blend one glyph pixel, clipped to the game area.
    fn pixel(&mut self, x: i32, y: i32, color: [u8; 3], alpha: u8) {
        if alpha != 0 && self.viewport.contains((x as f32, y as f32)) {
            blend(&mut self.pixels[y as usize * self.stride + x as usize], color, alpha);
        }
    }

    /// Fill a rectangle inside the game area.
    fn fill(&mut self, rect: Rect, color: [u8; 3], alpha: u8) {
        for row in self.pixels.chunks_exact_mut(self.stride).skip(rect.y).take(rect.height) {
            let span = &mut row[rect.x..rect.x + rect.width];
            if alpha == 255 {
                span.fill(rgb(color));
            } else {
                for pixel in span {
                    blend(pixel, color, alpha);
                }
            }
        }
    }

    /// Draw an original palette-indexed menu picture, fitted inside the rectangle.
    fn picture(&mut self, rect: Rect, image: &Image) {
        let width = rect.width.min(rect.height * image.width / image.height);
        let height = width * image.height / image.width;
        let left = rect.x + (rect.width - width) / 2;
        let top = rect.y + (rect.height - height) / 2;
        for y in 0..height {
            for x in 0..width {
                let [r, g, b, _] =
                    image.get((x * image.width / width) as i32, (y * image.height / height) as i32);
                self.pixels[(top + y) * self.stride + left + x] = rgb([r, g, b]);
            }
        }
    }
}

/// Convert an RGB triplet to the window's pixel format.
const fn rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

/// Alpha composite an interface color over the rendered scene.
fn blend(pixel: &mut u32, color: [u8; 3], alpha: u8) {
    let [_, r, g, b] = pixel.to_be_bytes();
    let alpha = u32::from(alpha);
    let channel = |under: u8, over: u8| {
        ((u32::from(under) * (255 - alpha) + u32::from(over) * alpha + 127) / 255) as u8
    };
    *pixel = rgb([channel(r, color[0]), channel(g, color[1]), channel(b, color[2])]);
}

/// Interface font with glyphs cached for the current viewport height.
struct Typeface {
    /// System font when one is available.
    font: Option<Font>,
    /// Antialiased glyph masks keyed by pixel size and character.
    glyphs: BTreeMap<(u16, char), (Metrics, Vec<u8>)>,
    /// Viewport height used for the cached glyphs.
    height: usize,
}

/// Text drawing on a surface.
struct Painter<'a, 'pixels> {
    /// Destination for text and panels.
    surface: &'a mut Surface<'pixels>,
    /// Font used for all text.
    typeface: &'a mut Typeface,
}

impl<'a, 'pixels> Painter<'a, 'pixels> {
    /// Prepare the typeface for the size of the surface.
    fn new(surface: &'a mut Surface<'pixels>, typeface: &'a mut Typeface) -> Self {
        if typeface.height != surface.viewport.height {
            typeface.height = surface.viewport.height;
            typeface.glyphs.clear();
        }
        Self { surface, typeface }
    }

    /// Paint centered antialiased text, shrinking long labels to fit.
    fn text(&mut self, rect: Rect, text: &str, size: f32, color: [u8; 3]) {
        if text.is_empty() || rect.width == 0 || rect.height == 0 {
            return;
        }
        let Typeface { font, glyphs, height } = &mut *self.typeface;
        let size = (size * *height as f32 / VIEW_HEIGHT as f32).round().max(1.0);
        let Some(font) = font else {
            self.bitmap_text(rect, text, size, color);
            return;
        };
        let measure = |px| text.chars().map(|ch| font.metrics(ch, px).advance_width).sum::<f32>();
        let fit = (size * (rect.width as f32 / measure(size)).min(1.0)).floor().max(1.0) as u16;
        let px = f32::from(fit);
        let mut x = rect.x as f32 + (rect.width as f32 - measure(px)) * 0.5;
        let baseline = font
            .horizontal_line_metrics(px)
            .map_or(rect.y as f32 + rect.height as f32 / 2.0 + px * 0.3, |metrics| {
                rect.y as f32 + (rect.height as f32 + metrics.ascent + metrics.descent) / 2.0
            }) as i32;
        for ch in text.chars() {
            let (metrics, mask) = glyphs.entry((fit, ch)).or_insert_with(|| font.rasterize(ch, px));
            let left = x.round() as i32 + metrics.xmin;
            let top = baseline - metrics.ymin - metrics.height as i32;
            for (i, &alpha) in mask.iter().enumerate() {
                self.surface.pixel(
                    left + (i % metrics.width) as i32,
                    top + (i / metrics.width) as i32,
                    color,
                    alpha,
                );
            }
            x += metrics.advance_width;
        }
    }

    /// Keep the text readable on systems without one of the known UI fonts.
    fn bitmap_text(&mut self, rect: Rect, text: &str, size: f32, color: [u8; 3]) {
        let count = text.chars().count();
        let scale = ((size / 5.0) as usize).min(rect.width / (count * 4)).max(1);
        let mut x = rect.x + rect.width.saturating_sub(count * 4 * scale) / 2;
        let top = rect.y + rect.height.saturating_sub(5 * scale) / 2;
        for ch in text.chars() {
            for y in 0..5 * scale {
                for dx in (0..3 * scale).filter(|dx| glyph(ch, y / scale, dx / scale)) {
                    self.surface.pixel((x + dx) as i32, (top + y) as i32, color, 255);
                }
            }
            x += 4 * scale;
        }
    }
}

impl Interface for Painter<'_, '_> {
    fn banner(&mut self, y: u32, width: u32, text: &str, color: [u8; 3]) {
        let left = (VIEW_WIDTH - width) / 2;
        let strip = self.surface.viewport.relative(left as usize, y as usize, width as usize, 16);
        self.surface.fill(strip, PANEL, 220);
        self.text(strip, text, 7.0, color);
    }
}

/// Desktop menu artwork and clickable controls.
pub struct Overlay {
    /// Font for menus and notices.
    typeface: Typeface,
    /// The episode and difficulty artwork shown beside navigation buttons.
    pictures: MenuArt<Image>,
    /// Menu buttons in game selection order.
    buttons: Vec<Rect>,
}

impl Overlay {
    /// Prepare title and menu artwork from the installed game data.
    pub fn new(dataset: &DataSet) -> Self {
        Self {
            typeface: Typeface { font: system_font(), glyphs: BTreeMap::new(), height: 0 },
            pictures: MenuArt::new(dataset, |image| image),
            buttons: Vec::new(),
        }
    }

    /// Find a menu button under the pointer.
    pub fn menu_index(&self, position: (f32, f32)) -> Option<usize> {
        self.buttons.iter().position(|button| button.contains(position))
    }

    /// Draw the active menu or gameplay prompts and desktop notices.
    pub fn draw(
        &mut self,
        surface: &mut Surface<'_>,
        game: &Game,
        menu: Option<&MenuView>,
        notice: Option<&str>,
    ) {
        self.buttons.clear();
        let view = surface.viewport;
        let mut painter = Painter::new(surface, &mut self.typeface);
        let Some(menu) = menu else {
            painter.draw_notices(game, notice);
            return;
        };
        let (left, top, width, height) = match game.state() {
            GameState::Menu(MenuAction::BackToDemo) => (58, 104, 204, 68),
            GameState::MainMenu => (12, 12, 192, 156),
            _ => (52, 12, 216, 156),
        };
        painter.surface.fill(view.relative(left, top, width, height), PANEL, 229);
        painter.surface.fill(view.relative(left, top, width, 1), ACCENT, 210);
        painter.text(view.relative(left + 8, top + 5, width - 16, 18), menu.title, 12.0, ACCENT);

        let mut row = top + 28;
        for line in menu.body.lines() {
            painter.text(view.relative(left + 8, row, width - 16, 8), line, 5.2, TEXT);
            row += 8;
        }
        row += 4;

        let options_width = if let Some(image) = self.pictures.selected(game) {
            painter.surface.picture(view.relative(left + 130, row, width - 139, 66), image);
            116
        } else {
            width - 18
        };
        let columns = if menu.entries.len() > 6 { 2 } else { 1 };
        let button_width = options_width / columns - 3;
        let rows = menu.entries.len().div_ceil(columns).max(1);
        for (index, label) in menu.entries.iter().enumerate() {
            let x = left + 9 + index / rows * (button_width + 3);
            let y = row + index % rows * 14;
            let button = view.relative(x, y, button_width, 12);
            let selected = index == menu.selected;
            painter.surface.fill(button, if selected { [23, 75, 72] } else { [17, 40, 51] }, 255);
            if selected {
                painter.surface.fill(view.relative(x, y, 1, 12), ACCENT, 255);
            }
            painter.text(view.relative(x + 2, y, button_width - 4, 12), label, 6.0, TEXT);
            self.buttons.push(button);
        }
        painter.text(
            view.relative(left + 8, top + height - 11, width - 16, 8),
            menu.hint,
            4.5,
            MUTED,
        );
    }
}

/// Use an installed UI font on Windows, macOS, or common Linux distributions.
fn system_font() -> Option<Font> {
    let windows =
        std::env::var_os("WINDIR").map(|path| PathBuf::from(path).join("Fonts/segoeui.ttf"));
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
    ];
    windows
        .into_iter()
        .chain(candidates.into_iter().map(PathBuf::from))
        .filter_map(|path| std::fs::read(path).ok())
        .find_map(|data| Font::from_bytes(data, FontSettings::default()).ok())
}
