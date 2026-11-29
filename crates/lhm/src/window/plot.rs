//! Time plot of the selected sensors, one strip per kind of value.

use std::collections::VecDeque;

use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use lhm_core::Value;

use crate::config::Units;
use crate::scene;

/// Distinguishable on both the light and the dark theme.
pub const PALETTE: [Color32; 10] = [
    Color32::from_rgb(0x3d, 0x8f, 0xd1),
    Color32::from_rgb(0xe0, 0x7b, 0x39),
    Color32::from_rgb(0x4c, 0xa6, 0x5a),
    Color32::from_rgb(0xd0, 0x4f, 0x5b),
    Color32::from_rgb(0x9a, 0x6f, 0xc9),
    Color32::from_rgb(0xb3, 0x8f, 0x1d),
    Color32::from_rgb(0x2a, 0xa8, 0xa0),
    Color32::from_rgb(0xd2, 0x62, 0xa8),
    Color32::from_rgb(0x7f, 0x8c, 0x99),
    Color32::from_rgb(0x8c, 0x6a, 0x4f),
];

pub struct Line<'a> {
    pub name: String,
    pub value: Value,
    pub points: Option<&'a VecDeque<(f64, f32)>>,
    pub color: Color32,
}

pub fn show(
    ui: &mut Ui,
    lines: &[Line],
    now: f64,
    window: f64,
    stroke: f32,
    units: Units,
    duration: impl Fn(u64) -> String,
) {
    let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let mut categories: Vec<&str> = Vec::new();
    for line in lines {
        if !categories.contains(&line.value.category()) {
            categories.push(line.value.category());
        }
    }
    let font = FontId::proportional(11.0);
    let left = 78.0;
    let bottom = 18.0;
    let plot = Rect::from_min_max(
        area.min + vec2(left, 6.0),
        area.max - vec2(8.0, bottom),
    );
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let weak = ui.visuals().weak_text_color();
    let grid = Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
    let x_of = |t: f64| plot.right() - ((now - t) / window) as f32 * plot.width();

    // Time axis, newest at the right.
    let steps = ((plot.width() / 110.0) as u32).clamp(1, 6);
    for i in 0..=steps {
        let ago = window * f64::from(i) / f64::from(steps);
        let x = x_of(now - ago);
        ui.painter().vline(x, plot.y_range(), grid);
        let text = if i == 0 { "0".to_owned() } else { format!("−{}", ago_text(ago.round() as u64, &duration)) };
        let align = if i == steps { Align2::LEFT_TOP } else { Align2::CENTER_TOP };
        let align = if i == 0 { Align2::RIGHT_TOP } else { align };
        ui.painter().text(pos2(x, plot.bottom() + 3.0), align, text, font.clone(), weak);
    }

    let gap = 8.0;
    let count = categories.len() as f32;
    let strip_height = (plot.height() - gap * (count - 1.0)) / count;
    let hover = response.hover_pos().filter(|p| plot.contains(*p));
    for (i, category) in categories.iter().enumerate() {
        let top = plot.top() + (strip_height + gap) * i as f32;
        let strip = Rect::from_min_size(pos2(plot.left(), top), vec2(plot.width(), strip_height));
        let members: Vec<&Line> = lines.iter().filter(|l| l.value.category() == *category).collect();
        let (low, high) = bounds(&members, now - window);
        let y_of = |v: f64| strip.bottom() - ((v - low) / (high - low)) as f32 * strip.height();

        let rows = if strip_height > 90.0 { 4 } else if strip_height > 40.0 { 2 } else { 1 };
        for row in 0..=rows {
            let v = low + (high - low) * f64::from(row) / f64::from(rows);
            ui.painter().hline(strip.x_range(), y_of(v), grid);
            let text = scene::text(members[0].value.with_number(v), units);
            let at = pos2(strip.left() - 5.0, y_of(v));
            // Labels at the edges stay inside, clear of the next strip.
            let align = match row {
                0 => Align2::RIGHT_BOTTOM,
                r if r == rows => Align2::RIGHT_TOP,
                _ => Align2::RIGHT_CENTER,
            };
            ui.painter().text(at, align, text, font.clone(), weak);
        }
        let painter = ui.painter().with_clip_rect(strip.expand(1.0));
        for line in &members {
            let Some(points) = line.points else { continue };
            let shape: Vec<Pos2> =
                points.iter().map(|(t, v)| pos2(x_of(*t), y_of(f64::from(*v)))).collect();
            painter.add(Shape::line(shape, Stroke::new(stroke, line.color)));
        }

        // Legend, with the values under the pointer if there is one.
        let mut y = strip.top() + 3.0;
        for line in &members {
            let mut text = line.name.clone();
            if let (Some(p), Some(points)) = (hover, line.points) {
                let time = now - f64::from((plot.right() - p.x) / plot.width()) * window;
                if let Some((_, v)) = nearest(points, time) {
                    let value = line.value.with_number(f64::from(v));
                    text.push_str(&format!(": {}", scene::text(value, units)));
                }
            }
            if y + 13.0 > strip.bottom() {
                break;
            }
            painter.rect_filled(
                Rect::from_min_size(pos2(strip.left() + 6.0, y + 5.0), vec2(10.0, 3.0)),
                1.0,
                line.color,
            );
            let at = pos2(strip.left() + 20.0, y);
            painter.text(at, Align2::LEFT_TOP, text, font.clone(), ui.visuals().text_color());
            y += 14.0;
        }
    }
    if let Some(p) = hover {
        ui.painter().vline(p.x, plot.y_range(), Stroke::new(1.0, weak));
    }
}

/// "2 min" for round durations, "7:30" for the rest.
fn ago_text(seconds: u64, duration: &impl Fn(u64) -> String) -> String {
    match seconds {
        s if s < 60 || s % 60 == 0 && (s < 3600 || s % 3600 == 0) => duration(s),
        s if s < 3600 => format!("{}:{:02}", s / 60, s % 60),
        s => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
    }
}

/// The point closest in time.
fn nearest(points: &VecDeque<(f64, f32)>, time: f64) -> Option<(f64, f32)> {
    let i = points.partition_point(|p| p.0 < time);
    let after = points.get(i);
    let before = i.checked_sub(1).and_then(|i| points.get(i));
    match (before, after) {
        (Some(b), Some(a)) => Some(if time - b.0 < a.0 - time { *b } else { *a }),
        (b, a) => b.or(a).copied(),
    }
}

/// Vertical range covering all visible points, with some air around it.
fn bounds(lines: &[&Line], oldest: f64) -> (f64, f64) {
    // Percentages read best on a fixed scale.
    if matches!(lines[0].value, Value::Load(_) | Value::Level(_)) {
        return (0.0, 100.0);
    }
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    for (t, v) in lines.iter().filter_map(|l| l.points).flatten() {
        if *t >= oldest {
            low = low.min(f64::from(*v));
            high = high.max(f64::from(*v));
        }
    }
    if low > high {
        return (0.0, 1.0);
    }
    if matches!(lines[0].value, Value::Throughput(_)) {
        low = 0.0;
    }
    // Keep a flat line off the edges.
    let pad = ((high - low) * 0.1).max(high.abs() * 0.01).max(0.5);
    ((low - pad).max(if low >= 0.0 { 0.0 } else { f64::MIN }), high + pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_point() {
        let points: VecDeque<(f64, f32)> = [(1.0, 10.0), (2.0, 20.0), (4.0, 40.0)].into();
        assert_eq!(nearest(&points, 0.0), Some((1.0, 10.0)));
        assert_eq!(nearest(&points, 2.4), Some((2.0, 20.0)));
        assert_eq!(nearest(&points, 3.6), Some((4.0, 40.0)));
        assert_eq!(nearest(&points, 9.0), Some((4.0, 40.0)));
        assert_eq!(nearest(&VecDeque::new(), 9.0), None);
    }

    #[test]
    fn bounds_never_collapse() {
        let points: VecDeque<(f64, f32)> = [(1.0, 0.0), (2.0, 0.0)].into();
        let line = Line {
            name: String::new(),
            value: Value::Temperature(0.0),
            points: Some(&points),
            color: Color32::RED,
        };
        let (low, high) = bounds(&[&line], 0.0);
        assert!(high > low);
        let (low, high) = bounds(&[&line], 100.0);
        assert!(high > low);
    }
}
