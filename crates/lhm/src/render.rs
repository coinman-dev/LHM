//! Software rendering of the gadget into an RGBA pixmap.

use std::collections::HashMap;
use std::fs;
use std::process::Command;

use fontdue::{Font, FontSettings, Metrics};
use lhm_core::HardwareKind;
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point, Rect,
    SpreadMode, Transform,
};

use crate::config::{self, Style};
use crate::gadget_menu::{self, Entry, Kind};
use crate::scene::{Cell, Item, Scene};

/// Tried in order when fontconfig cannot be asked.
const FALLBACK_FONTS: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
];

/// Sizes in logical pixels, derived from the font size.
struct Layout {
    pad_x: f32,
    pad_y: f32,
    row_h: f32,
    /// Extra space above every header except the first.
    header_gap: f32,
    icon: f32,
    bar_w: f32,
    bar_h: f32,
}

impl Layout {
    fn new(font_size: f32) -> Self {
        Self {
            pad_x: 7.0,
            pad_y: 5.0,
            row_h: (font_size * 1.2).round(),
            header_gap: (font_size * 0.2).round(),
            icon: (font_size + 1.0).round(),
            bar_w: (font_size * 4.6).round(),
            bar_h: (font_size * 0.62).round(),
        }
    }
}

struct Glyph {
    metrics: Metrics,
    coverage: Vec<u8>,
}

pub struct Renderer {
    style: Style,
    layout: Layout,
    regular: Font,
    bold: Font,
    /// The font has no real bold face; thicken the regular one instead.
    fake_bold: bool,
    /// Rasterized glyphs for `glyph_px`, keyed by (bold, char).
    glyphs: HashMap<(bool, char), Glyph>,
    glyph_px: f32,
    pixmap: Option<Pixmap>,
}

impl Renderer {
    pub fn new(style: &Style) -> Result<Self, String> {
        let (regular, bold, fake_bold) = load_fonts(&style.font)?;
        Ok(Self {
            layout: Layout::new(style.font_size),
            style: style.clone(),
            regular,
            bold,
            fake_bold,
            glyphs: HashMap::new(),
            glyph_px: 0.0,
            pixmap: None,
        })
    }

    /// Content height in logical pixels.
    pub fn height(&self, scene: &Scene) -> u32 {
        let l = &self.layout;
        let mut h = l.pad_y * 2.0;
        for (i, item) in scene.iter().enumerate() {
            h += l.row_h;
            if i > 0 && matches!(item, Item::Header { .. }) {
                h += l.header_gap;
            }
        }
        h.ceil().max(1.0) as u32
    }

    /// Render into a `width`×`height` buffer of physical pixels, where one
    /// logical pixel is `scale` physical ones.
    pub fn draw(&mut self, scene: &Scene, width: u32, height: u32, scale: f32) -> Option<&Pixmap> {
        let mut pixmap = match self.pixmap.take() {
            Some(p) if p.width() == width && p.height() == height => p,
            _ => Pixmap::new(width, height)?,
        };
        pixmap.fill(Color::TRANSPARENT);

        let px = self.style.font_size * scale;
        self.set_px(px);

        let (w, h) = (width as f32, height as f32);
        if let Some(bg) = rounded_rect(0.0, 0.0, w, h, self.style.corner_radius * scale) {
            fill(&mut pixmap, &bg, self.style.background, Transform::identity());
        }

        let l = &self.layout;
        let (pad_x, row_h) = (l.pad_x * scale, l.row_h * scale);
        let (icon, bar_w, bar_h) = (l.icon * scale, l.bar_w * scale, l.bar_h * scale);
        let header_gap = l.header_gap * scale;
        // Puts the baseline so capital letters sit centred in the row.
        let baseline_offset = row_h / 2.0 + 0.36 * px;
        let right = w - pad_x;
        let gap = 6.0 * scale;

        let mut y = self.layout.pad_y * scale;
        for (i, item) in scene.iter().enumerate() {
            match item {
                Item::Header { kind, title } => {
                    if i > 0 {
                        y += header_gap;
                    }
                    let top = y.round();
                    draw_icon(&mut pixmap, *kind, pad_x.round(), (top + (row_h - icon) / 2.0).round(), icon);
                    let x = pad_x + icon + 4.0 * scale;
                    let title = self.fit(title, true, right - x);
                    self.text(&mut pixmap, &title, true, x, top + baseline_offset, self.style.header);
                }
                Item::Row { label, cell } => {
                    let top = y.round();
                    let value_w = match cell {
                        Cell::Text(value) => {
                            let value_w = self.measure(value, false);
                            self.text(&mut pixmap, value, false, right - value_w, top + baseline_offset, self.style.text);
                            value_w
                        }
                        Cell::Bar(fraction) => {
                            let bar_y = (top + (row_h - bar_h) / 2.0).round();
                            let area = ((right - bar_w).round(), bar_y, bar_w.round(), bar_h.round());
                            self.bar(&mut pixmap, area, *fraction, scale);
                            bar_w
                        }
                    };
                    let label = self.fit(label, false, right - value_w - gap - pad_x);
                    self.text(&mut pixmap, &label, false, pad_x, top + baseline_offset, self.style.text);
                }
            }
            y += row_h;
        }

        self.pixmap = Some(pixmap);
        self.pixmap.as_ref()
    }

    fn set_px(&mut self, px: f32) {
        if px != self.glyph_px {
            self.glyphs.clear();
            self.glyph_px = px;
        }
    }

    /// Logical width the gadget menu needs.
    pub fn menu_width(&mut self, entries: &[Entry]) -> u32 {
        self.set_px(gadget_menu::FONT);
        let stepper = gadget_menu::STEP_BUTTON * 2.0 + gadget_menu::STEP_VALUE;
        let mut width: f32 = 0.0;
        for entry in entries {
            if let Entry::Item { label, kind, .. } = entry {
                let extra = if matches!(kind, Kind::Stepper(_)) { stepper } else { 0.0 };
                width = width.max(self.measure(label, false) + extra);
            }
        }
        (width + MENU_INDENT + 16.0 + gadget_menu::PAD * 2.0).ceil() as u32
    }

    pub fn draw_menu(
        &mut self,
        entries: &[Entry],
        hover: Option<usize>,
        (width, height): (u32, u32),
        scale: f32,
    ) -> Option<Pixmap> {
        const BACKGROUND: config::Color = config::Color([0x2a, 0x2e, 0x32, 0xfa]);
        const BORDER: config::Color = config::Color([0x5a, 0x60, 0x66, 0xff]);
        const HOVER: config::Color = config::Color([0x3d, 0xae, 0xe9, 0x70]);
        const TEXT: config::Color = config::Color([0xf0, 0xf2, 0xf4, 0xff]);

        let mut pixmap = Pixmap::new(width, height)?;
        self.set_px(gadget_menu::FONT * scale);
        let (w, h) = (width as f32, height as f32);
        let radius = 4.0 * scale;
        let line = scale.round().max(1.0);
        fill(&mut pixmap, &rounded_rect(0.0, 0.0, w, h, radius)?, BORDER, Transform::identity());
        // Cut the interior out of the border before filling it translucently.
        let inner = rounded_rect(line, line, w - 2.0 * line, h - 2.0 * line, radius - line)?;
        let mut clear = Paint { blend_mode: tiny_skia::BlendMode::Clear, ..Paint::default() };
        clear.anti_alias = true;
        pixmap.fill_path(&inner, &clear, FillRule::Winding, Transform::identity(), None);
        fill(&mut pixmap, &inner, BACKGROUND, Transform::identity());

        let pad = gadget_menu::PAD * scale;
        let mut y = pad;
        for (i, entry) in entries.iter().enumerate() {
            let row = gadget_menu::entry_height(entry) * scale;
            match entry {
                Entry::Separator => {
                    let path = rounded_rect(pad, (y + row / 2.0).round(), w - 2.0 * pad, line, 0.0)?;
                    fill(&mut pixmap, &path, BORDER, Transform::identity());
                }
                Entry::Item { label, kind, .. } => {
                    if hover == Some(i) {
                        let path = rounded_rect(pad, y, w - 2.0 * pad, row, 3.0 * scale)?;
                        fill(&mut pixmap, &path, HOVER, Transform::identity());
                    }
                    let baseline = y + row / 2.0 + 0.36 * self.glyph_px;
                    let x = pad + MENU_INDENT * scale;
                    self.text_pass(&mut pixmap, label, false, x, baseline, TEXT);
                    match kind {
                        Kind::Plain | Kind::Check(false) => {}
                        Kind::Check(true) => {
                            let size = 12.0 * scale;
                            let origin = Transform::from_scale(size / 12.0, size / 12.0)
                                .post_translate(pad + 7.0 * scale, y + (row - size) / 2.0);
                            fill(&mut pixmap, &check_mark()?, TEXT, origin);
                        }
                        Kind::Stepper(value) => {
                            let button = gadget_menu::STEP_BUTTON * scale;
                            let field = gadget_menu::STEP_VALUE * scale;
                            let minus = w - pad - button * 2.0 - field;
                            for (text, left, space) in
                                [("–", minus, button), (value, minus + button, field), ("+", w - pad - button, button)]
                            {
                                let x = left + (space - self.measure(text, false)) / 2.0;
                                self.text_pass(&mut pixmap, text, false, x, baseline, TEXT);
                            }
                        }
                    }
                }
            }
            y += row;
        }
        Some(pixmap)
    }

    /// A square image with `text` as large as fits, for tray icons.
    pub fn text_icon(&self, text: &str, size: u32, color: [u8; 4]) -> Option<Pixmap> {
        let mut pixmap = Pixmap::new(size, size)?;
        let font = &self.bold;
        let advance = |px: f32| text.chars().map(|c| font.metrics(c, px).advance_width).sum::<f32>();
        let full = size as f32;
        // Digits are about 0.72 em tall.
        let px = (full / advance(1.0).max(0.1)).min(full / 0.8);
        let baseline = ((full + 0.72 * px) / 2.0).round() as i32;
        let mut pen = (full - advance(px)) / 2.0;
        for ch in text.chars() {
            let (metrics, coverage) = font.rasterize(ch, px);
            let x = pen.round() as i32 + metrics.xmin;
            let y = baseline - metrics.ymin - metrics.height as i32;
            pen += metrics.advance_width;
            let glyph = Glyph { metrics, coverage };
            blend_glyph(pixmap.data_mut(), size as i32, size as i32, x, y, &glyph, color);
        }
        Some(pixmap)
    }

    /// Draw a load bar into `area` (x, y, width, height in physical pixels).
    fn bar(&self, pixmap: &mut Pixmap, area: (f32, f32, f32, f32), fraction: f32, scale: f32) {
        let (x, y, w, h) = area;
        let radius = 1.5 * scale;
        if let Some(track) = rounded_rect(x, y, w, h, radius) {
            fill(pixmap, &track, self.style.bar_track, Transform::identity());
        }
        let filled = (w * fraction).round();
        if filled < 1.0 {
            return;
        }
        let Some(path) = rounded_rect(x, y, filled, h, radius.min(filled / 2.0)) else { return };
        // A gentle top-to-bottom sheen, like the original gadget's bars.
        let [r, g, b, a] = self.style.bar_fill.0;
        let lighten = |c: u8| c.saturating_add(((255 - c) as f32 * 0.35) as u8);
        let stops = vec![
            GradientStop::new(0.0, Color::from_rgba8(lighten(r), lighten(g), lighten(b), a)),
            GradientStop::new(1.0, Color::from_rgba8(r, g, b, a)),
        ];
        let gradient = LinearGradient::new(
            Point::from_xy(0.0, y),
            Point::from_xy(0.0, y + h),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        );
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        match gradient {
            Some(shader) => paint.shader = shader,
            None => paint.set_color_rgba8(r, g, b, a),
        }
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    fn glyph(&mut self, bold: bool, ch: char) -> &Glyph {
        let font = if bold { &self.bold } else { &self.regular };
        let px = self.glyph_px;
        self.glyphs.entry((bold, ch)).or_insert_with(|| {
            let (metrics, coverage) = font.rasterize(ch, px);
            Glyph { metrics, coverage }
        })
    }

    fn kern(&self, bold: bool, left: Option<char>, right: char) -> f32 {
        let font = if bold { &self.bold } else { &self.regular };
        left.and_then(|l| font.horizontal_kern(l, right, self.glyph_px)).unwrap_or(0.0)
    }

    /// Advance width of `text` in physical pixels.
    fn measure(&mut self, text: &str, bold: bool) -> f32 {
        let mut width = 0.0;
        let mut prev = None;
        for ch in text.chars() {
            width += self.kern(bold, prev, ch) + self.glyph(bold, ch).metrics.advance_width;
            prev = Some(ch);
        }
        width
    }

    /// Shorten `text` with an ellipsis until it fits into `max_width`.
    fn fit(&mut self, text: &str, bold: bool, max_width: f32) -> String {
        if self.measure(text, bold) <= max_width {
            return text.to_owned();
        }
        let mut chars: Vec<char> = text.chars().collect();
        while chars.pop().is_some() {
            let candidate: String = chars.iter().collect::<String>().trim_end().to_owned() + "…";
            if self.measure(&candidate, bold) <= max_width {
                return candidate;
            }
        }
        String::new()
    }

    fn text(&mut self, pixmap: &mut Pixmap, text: &str, bold: bool, x: f32, baseline: f32, color: config::Color) {
        // A soft drop shadow keeps the text readable over bright wallpapers.
        let offset = (self.glyph_px / 14.0).round().max(1.0);
        let shadow = config::Color([0, 0, 0, (color.0[3] as u32 * 110 / 255) as u8]);
        self.text_pass(pixmap, text, bold, x + offset, baseline + offset, shadow);
        self.text_pass(pixmap, text, bold, x, baseline, color);
    }

    fn text_pass(&mut self, pixmap: &mut Pixmap, text: &str, bold: bool, x: f32, baseline: f32, color: config::Color) {
        let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
        let embolden = if bold && self.fake_bold { (self.glyph_px / 14.0).round().max(1.0) as i32 } else { 0 };
        let baseline = baseline.round() as i32;
        let mut pen = x;
        let mut prev = None;
        for ch in text.chars() {
            pen += self.kern(bold, prev, ch);
            prev = Some(ch);
            let glyph = self.glyph(bold, ch);
            let gx = pen.round() as i32 + glyph.metrics.xmin;
            let gy = baseline - glyph.metrics.ymin - glyph.metrics.height as i32;
            pen += glyph.metrics.advance_width;
            for shift in 0..=embolden {
                blend_glyph(pixmap.data_mut(), width, height, gx + shift, gy, glyph, color.0);
            }
        }
    }
}

/// Space left of the menu labels for check marks.
const MENU_INDENT: f32 = 26.0;

/// On a 12×12 grid.
fn check_mark() -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(0.5, 6.5);
    pb.line_to(2.0, 5.0);
    pb.line_to(4.5, 7.5);
    pb.line_to(10.0, 2.0);
    pb.line_to(11.5, 3.5);
    pb.line_to(4.5, 10.5);
    pb.close();
    pb.finish()
}

/// The program icon; keep in sync with packaging/io.github.coinman_dev.LHM.svg.
pub fn logo(size: u32) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(size, size)?;
    let transform = Transform::from_scale(size as f32 / 64.0, size as f32 / 64.0);
    let mut shape = |path: Path, rgb: u32| {
        let color = config::Color([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]);
        fill(&mut pixmap, &path, color, transform);
    };
    for pin in [17.0, 29.5, 42.0] {
        shape(rounded_rect(pin, 2.0, 5.0, 60.0, 2.0)?, 0xd6b54a);
        shape(rounded_rect(2.0, pin, 60.0, 5.0, 2.0)?, 0xd6b54a);
    }
    shape(rounded_rect(8.0, 8.0, 48.0, 48.0, 7.0)?, 0x12304a);
    shape(rounded_rect(16.0, 34.0, 8.0, 14.0, 2.0)?, 0x6fe07a);
    shape(rounded_rect(28.0, 25.0, 8.0, 23.0, 2.0)?, 0x7fb6dc);
    shape(rounded_rect(40.0, 16.0, 8.0, 32.0, 2.0)?, 0xf0925a);
    Some(pixmap)
}

/// A hardware pictogram as a standalone image.
pub fn hardware_icon(kind: HardwareKind, size: u32) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(size, size)?;
    draw_icon(&mut pixmap, kind, 0.0, 0.0, size as f32);
    Some(pixmap)
}

/// Composite a coverage bitmap in `color` (straight RGBA) onto premultiplied
/// RGBA pixels.
fn blend_glyph(data: &mut [u8], width: i32, height: i32, gx: i32, gy: i32, glyph: &Glyph, color: [u8; 4]) {
    let (gw, gh) = (glyph.metrics.width as i32, glyph.metrics.height as i32);
    for row in 0..gh {
        let y = gy + row;
        if y < 0 || y >= height {
            continue;
        }
        for col in 0..gw {
            let x = gx + col;
            if x < 0 || x >= width {
                continue;
            }
            let coverage = glyph.coverage[(row * gw + col) as usize] as u32;
            if coverage == 0 {
                continue;
            }
            let alpha = coverage * color[3] as u32 / 255;
            let inverse = 255 - alpha;
            let i = ((y * width + x) * 4) as usize;
            for c in 0..3 {
                data[i + c] = ((color[c] as u32 * alpha + data[i + c] as u32 * inverse + 127) / 255) as u8;
            }
            data[i + 3] = ((255 * alpha + data[i + 3] as u32 * inverse + 127) / 255) as u8;
        }
    }
}

fn fill(pixmap: &mut Pixmap, path: &Path, color: config::Color, transform: Transform) {
    let [r, g, b, a] = color.0;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color_rgba8(r, g, b, a);
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    let r = radius.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Small pictograms drawn on a 16×16 grid and scaled to `size`.
fn draw_icon(pixmap: &mut Pixmap, kind: HardwareKind, x: f32, y: f32, size: f32) {
    const GOLD: u32 = 0xd6b54a;
    const SILVER: u32 = 0xc0c8d0;
    const STEEL: u32 = 0x8fa3b5;
    const DARK: u32 = 0x26333f;
    const PCB: u32 = 0x3f9b54;

    let transform = Transform::from_scale(size / 16.0, size / 16.0).post_translate(x, y);
    let mut shape = |path: Option<Path>, rgb: u32| {
        if let Some(path) = path {
            let color = config::Color([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]);
            fill(pixmap, &path, color, transform);
        }
    };
    let rect = |x, y, w, h| rounded_rect(x, y, w, h, 0.0);

    match kind {
        HardwareKind::Cpu => {
            for pin in [4.5, 8.0, 11.5] {
                shape(rect(pin - 0.6, 1.0, 1.2, 14.0), GOLD);
                shape(rect(1.0, pin - 0.6, 14.0, 1.2), GOLD);
            }
            shape(rounded_rect(2.5, 2.5, 11.0, 11.0, 1.2), STEEL);
            shape(rect(5.5, 5.5, 5.0, 5.0), DARK);
        }
        HardwareKind::Memory => {
            shape(rect(1.0, 4.5, 14.0, 6.5), PCB);
            for chip in [2.3, 6.5, 10.7] {
                shape(rect(chip, 5.8, 3.0, 3.2), DARK);
            }
            shape(rect(1.5, 11.0, 5.7, 1.5), GOLD);
            shape(rect(8.3, 11.0, 6.2, 1.5), GOLD);
        }
        HardwareKind::Gpu => {
            shape(rect(1.0, 2.5, 1.4, 11.0), SILVER);
            shape(rect(2.4, 4.0, 12.6, 7.0), 0x55616d);
            shape(PathBuilder::from_circle(9.5, 7.5, 2.7), SILVER);
            shape(PathBuilder::from_circle(9.5, 7.5, 0.9), 0x55616d);
            shape(rect(4.0, 11.0, 5.0, 1.6), GOLD);
        }
        HardwareKind::Storage => {
            shape(rounded_rect(1.5, 3.5, 13.0, 9.0, 1.5), SILVER);
            shape(rect(2.3, 9.2, 11.4, 2.5), STEEL);
            shape(PathBuilder::from_circle(12.2, 10.45, 0.8), 0x6fe07a);
        }
        HardwareKind::Network => {
            shape(rounded_rect(1.5, 2.5, 13.0, 9.0, 1.0), SILVER);
            shape(rect(2.7, 3.7, 10.6, 6.6), 0x3d8fd1);
            shape(rect(7.0, 11.5, 2.0, 1.5), SILVER);
            shape(rect(4.5, 13.0, 7.0, 1.2), SILVER);
        }
        HardwareKind::Battery => {
            shape(rounded_rect(1.0, 4.5, 12.5, 7.0, 1.2), SILVER);
            shape(rect(13.5, 6.5, 1.5, 3.0), SILVER);
            shape(rect(2.2, 5.7, 7.5, 4.6), 0x6fe07a);
        }
        HardwareKind::Chip => {
            shape(rounded_rect(2.0, 2.0, 12.0, 12.0, 1.5), PCB);
            shape(rect(5.0, 5.0, 6.0, 6.0), DARK);
            for dot in [3.6, 12.4] {
                shape(PathBuilder::from_circle(dot, 3.6, 0.7), GOLD);
                shape(PathBuilder::from_circle(dot, 12.4, 0.7), GOLD);
            }
        }
    }
}

/// Load the regular and bold faces for a family name or font file path.
/// The third value is true when no separate bold face was found.
fn load_fonts(spec: &str) -> Result<(Font, Font, bool), String> {
    let load = |path: &str, index: u32| -> Result<Font, String> {
        let data = fs::read(path).map_err(|e| format!("cannot read font {path}: {e}"))?;
        let settings = FontSettings { collection_index: index, ..FontSettings::default() };
        Font::from_bytes(data, settings).map_err(|e| format!("cannot parse font {path}: {e}"))
    };

    if spec.contains('/') {
        return Ok((load(spec, 0)?, load(spec, 0)?, true));
    }
    if let Some((path, index)) = fc_match(spec) {
        let bold = fc_match(&format!("{spec}:bold")).filter(|b| *b != (path.clone(), index));
        if let Ok(regular) = load(&path, index) {
            return Ok(match bold.and_then(|(p, i)| load(&p, i).ok()) {
                Some(bold) => (regular, bold, false),
                None => (regular, load(&path, index)?, true),
            });
        }
    }
    FALLBACK_FONTS
        .iter()
        .find_map(|path| Some((load(path, 0).ok()?, load(path, 0).ok()?, true)))
        .ok_or_else(|| format!("no usable font found for {spec:?}; set style.font to a .ttf path"))
}

/// Ask fontconfig which file provides a font pattern.
fn fc_match(pattern: &str) -> Option<(String, u32)> {
    let output = Command::new("fc-match").args(["--format", "%{file}\n%{index}", pattern]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let (file, index) = text.split_once('\n')?;
    Some((file.to_owned(), index.trim().parse().unwrap_or(0)))
}
