//! Technical drawings in the preview, like a page: DXF files are drawn
//! from their geometry (lines, circles, arcs, polylines, ellipses,
//! splines, also inside blocks), DWG files show the preview image that
//! AutoCAD saves inside them. Pure Rust, nothing to install.

use resvg::tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

pub const EXTS: &[&str] = &["dxf", "dwg"];

/// What the preview shows next to a DXF drawing: its layers and sizes.
#[derive(Clone, Default)]
pub struct Info {
    /// Layer names with their colour, in the drawing's order.
    pub layers: Vec<(String, [u8; 3])>,
    /// Width and height of everything drawn, in drawing units.
    pub size: Option<(f64, f64)>,
    /// "mm", "cm", "m", "in"... or empty when the file does not say.
    pub units: &'static str,
    /// Measurements written in the drawing's dimensions.
    pub dims: Vec<f64>,
}

fn infos() -> &'static Mutex<HashMap<String, Info>> {
    static I: OnceLock<Mutex<HashMap<String, Info>>> = OnceLock::new();
    I.get_or_init(Default::default)
}

fn hidden_map() -> &'static Mutex<HashMap<String, HashSet<String>>> {
    static H: OnceLock<Mutex<HashMap<String, HashSet<String>>>> = OnceLock::new();
    H.get_or_init(Default::default)
}

/// Layers and sizes of a drawing already shown in the preview.
pub fn info(path: &str) -> Option<Info> {
    infos().lock().ok()?.get(path).cloned()
}

pub fn is_hidden(path: &str, layer: &str) -> bool {
    hidden_map().lock().map(|m| m.get(path).is_some_and(|s| s.contains(layer))).unwrap_or(false)
}

/// Shows or hides a layer; the preview must then be drawn again.
pub fn toggle_layer(path: &str, layer: &str) {
    if let Ok(mut m) = hidden_map().lock() {
        let set = m.entry(path.to_string()).or_default();
        if !set.remove(layer) {
            set.insert(layer.to_string());
        }
    }
}

/// AutoCAD colour index to RGB, darkened where it would vanish on white paper.
fn aci(i: u8) -> [u8; 3] {
    match i {
        1 => [220, 30, 30],
        2 => [180, 150, 0],
        3 => [20, 150, 40],
        4 => [0, 150, 170],
        5 => [30, 60, 220],
        6 => [190, 30, 190],
        8 => [110, 110, 110],
        9 => [150, 150, 150],
        _ => [30, 30, 36],
    }
}

fn units_name(u: dxf::enums::Units) -> &'static str {
    use dxf::enums::Units as U;
    match u {
        U::Millimeters => "mm",
        U::Centimeters => "cm",
        U::Meters => "m",
        U::Kilometers => "km",
        U::Inches => "in",
        U::Feet => "ft",
        U::Yards => "yd",
        U::Miles => "mi",
        _ => "",
    }
}

pub fn render(path: &str, px: u32) -> Option<egui::ColorImage> {
    if path.to_lowercase().ends_with(".dwg") {
        dwg_preview(path)
    } else {
        dxf(path, px)
    }
}

/// A shape in drawing units: points, closed, colour.
enum Shape {
    Poly(Vec<(f64, f64)>, bool, [u8; 3]),
}

fn arc_points(cx: f64, cy: f64, rx: f64, ry: f64, rot: f64, a0: f64, a1: f64) -> Vec<(f64, f64)> {
    let mut a1 = a1;
    while a1 <= a0 {
        a1 += std::f64::consts::TAU;
    }
    let n = (((a1 - a0) / std::f64::consts::TAU) * 96.0).ceil().max(8.0) as usize;
    let (s, c) = rot.sin_cos();
    (0..=n)
        .map(|i| {
            let t = a0 + (a1 - a0) * i as f64 / n as f64;
            let (x, y) = (rx * t.cos(), ry * t.sin());
            (cx + x * c - y * s, cy + x * s + y * c)
        })
        .collect()
}

/// LWPOLYLINE/POLYLINE vertex list with bulges (arcs between vertices).
fn bulged(pts: &[(f64, f64, f64)], closed: bool) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let n = pts.len();
    for i in 0..n {
        let (x0, y0, b) = pts[i];
        out.push((x0, y0));
        if b.abs() < 1e-9 || (!closed && i + 1 == n) {
            continue;
        }
        let (x1, y1, _) = pts[(i + 1) % n];
        // Arc through the two points with included angle 4·atan(bulge).
        let theta = 4.0 * b.atan();
        let d = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
        if d < 1e-12 {
            continue;
        }
        let r = d / (2.0 * (theta / 2.0).sin());
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let h = r * (theta / 2.0).cos();
        let (ux, uy) = ((y0 - y1) / d, (x1 - x0) / d);
        let (cx, cy) = (mx + ux * h, my + uy * h);
        let a0 = (y0 - cy).atan2(x0 - cx);
        let steps = ((theta.abs() / std::f64::consts::TAU) * 96.0).ceil().max(4.0) as usize;
        for k in 1..steps {
            let t = a0 + theta * k as f64 / steps as f64;
            out.push((cx + r.abs() * t.cos(), cy + r.abs() * t.sin()));
        }
    }
    out
}

/// Colour of an entity: its own, or its layer's.
fn color_of(c: &dxf::Color, layer: &str, layers: &HashMap<String, [u8; 3]>) -> [u8; 3] {
    match c.index() {
        Some(i) if !c.is_by_layer() && !c.is_by_block() => aci(i),
        _ => layers.get(layer).copied().unwrap_or([30, 30, 36]),
    }
}

/// The geometry of a dimension: its block holds lines and arrows already
/// placed in the drawing.
fn dimension_block(name: &str, out: &mut Vec<Shape>, drawing: &dxf::Drawing, rgb: [u8; 3], depth: u32) {
    let Some(block) = drawing.blocks().find(|b| b.name == name) else { return };
    for be in &block.entities {
        shapes_of(&be.specific, out, drawing, depth + 1, rgb);
    }
}

fn shapes_of(e: &dxf::entities::EntityType, out: &mut Vec<Shape>, drawing: &dxf::Drawing, depth: u32, rgb: [u8; 3]) {
    use dxf::entities::EntityType as T;
    match e {
        T::RotatedDimension(d) if depth < 4 => dimension_block(&d.dimension_base.block_name, out, drawing, rgb, depth),
        T::RadialDimension(d) if depth < 4 => dimension_block(&d.dimension_base.block_name, out, drawing, rgb, depth),
        T::DiameterDimension(d) if depth < 4 => dimension_block(&d.dimension_base.block_name, out, drawing, rgb, depth),
        T::AngularThreePointDimension(d) if depth < 4 => dimension_block(&d.dimension_base.block_name, out, drawing, rgb, depth),
        T::OrdinateDimension(d) if depth < 4 => dimension_block(&d.dimension_base.block_name, out, drawing, rgb, depth),
        T::Line(l) => out.push(Shape::Poly(vec![(l.p1.x, l.p1.y), (l.p2.x, l.p2.y)], false, rgb)),
        T::Circle(c) => out.push(Shape::Poly(arc_points(c.center.x, c.center.y, c.radius, c.radius, 0.0, 0.0, std::f64::consts::TAU), true, rgb)),
        T::Arc(a) => out.push(Shape::Poly(arc_points(a.center.x, a.center.y, a.radius, a.radius, 0.0, a.start_angle.to_radians(), a.end_angle.to_radians()), false, rgb)),
        T::Ellipse(el) => {
            let (mx, my) = (el.major_axis.x, el.major_axis.y);
            let rx = (mx * mx + my * my).sqrt();
            let ry = rx * el.minor_axis_ratio;
            out.push(Shape::Poly(arc_points(el.center.x, el.center.y, rx, ry, my.atan2(mx), el.start_parameter, el.end_parameter), false, rgb));
        }
        T::LwPolyline(p) => {
            let pts: Vec<(f64, f64, f64)> = p.vertices.iter().map(|v| (v.x, v.y, v.bulge)).collect();
            let closed = p.is_closed();
            out.push(Shape::Poly(bulged(&pts, closed), closed, rgb));
        }
        T::Polyline(p) => {
            let pts: Vec<(f64, f64, f64)> = p.vertices().map(|v| (v.location.x, v.location.y, v.bulge)).collect();
            let closed = p.is_closed();
            out.push(Shape::Poly(bulged(&pts, closed), closed, rgb));
        }
        T::Spline(s) => {
            let pts: Vec<(f64, f64)> = if s.fit_points.len() >= 2 { s.fit_points.iter().map(|p| (p.x, p.y)).collect() } else { s.control_points.iter().map(|p| (p.x, p.y)).collect() };
            if pts.len() >= 2 {
                out.push(Shape::Poly(pts, false, rgb));
            }
        }
        T::Solid(s) => out.push(Shape::Poly(vec![(s.first_corner.x, s.first_corner.y), (s.second_corner.x, s.second_corner.y), (s.fourth_corner.x, s.fourth_corner.y), (s.third_corner.x, s.third_corner.y)], true, rgb)),
        T::Insert(ins) if depth < 4 => {
            // A block placed in the drawing: its entities, moved, scaled and rotated.
            let Some(block) = drawing.blocks().find(|b| b.name == ins.name) else { return };
            let mut inner = Vec::new();
            for be in &block.entities {
                shapes_of(&be.specific, &mut inner, drawing, depth + 1, rgb);
            }
            let (s, c) = ins.rotation.to_radians().sin_cos();
            let (bx, by) = (block.base_point.x, block.base_point.y);
            for Shape::Poly(pts, closed, col) in inner {
                let moved = pts
                    .into_iter()
                    .map(|(x, y)| {
                        let (x, y) = ((x - bx) * ins.x_scale_factor, (y - by) * ins.y_scale_factor);
                        (ins.location.x + x * c - y * s, ins.location.y + x * s + y * c)
                    })
                    .collect();
                out.push(Shape::Poly(moved, closed, col));
            }
        }
        _ => {}
    }
}

fn dxf(path: &str, px: u32) -> Option<egui::ColorImage> {
    // The parser is strict and old files are not: never let it take Scovo down.
    let path_s = path.to_string();
    let path = path.to_string();
    let drawing = std::panic::catch_unwind(move || dxf::Drawing::load_file(&path).ok()).ok().flatten()?;
    let layer_rgb: HashMap<String, [u8; 3]> = drawing.layers().map(|l| (l.name.clone(), l.color.index().map(aci).unwrap_or([30, 30, 36]))).collect();
    let mut shapes = Vec::new();
    let mut used: Vec<String> = Vec::new();
    let mut dims = Vec::new();
    for e in drawing.entities() {
        let layer = &e.common.layer;
        if !used.contains(layer) {
            used.push(layer.clone());
        }
        use dxf::entities::EntityType as T;
        let m = match &e.specific {
            T::RotatedDimension(d) => Some(d.dimension_base.actual_measurement),
            T::RadialDimension(d) => Some(d.dimension_base.actual_measurement),
            T::DiameterDimension(d) => Some(d.dimension_base.actual_measurement),
            T::OrdinateDimension(d) => Some(d.dimension_base.actual_measurement),
            _ => None,
        };
        if let Some(m) = m.filter(|m| m.is_finite() && *m > 0.0) {
            dims.push(m);
        }
        if is_hidden(&path_s, layer) {
            continue;
        }
        let rgb = color_of(&e.common.color, layer, &layer_rgb);
        shapes_of(&e.specific, &mut shapes, &drawing, 0, rgb);
    }
    let pts = shapes.iter().flat_map(|Shape::Poly(p, _, _)| p.iter()).filter(|(x, y)| x.is_finite() && y.is_finite());
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let drawn = !(shapes.is_empty() || x1 <= x0 && y1 <= y0);
    let layers = used.iter().map(|l| (l.clone(), layer_rgb.get(l).copied().unwrap_or([30, 30, 36]))).collect();
    let size = drawn.then_some((x1 - x0, y1 - y0)).or_else(|| info(&path_s).and_then(|i| i.size));
    let units = units_name(drawing.header.default_drawing_units);
    if let Ok(mut m) = infos().lock() {
        if m.len() > 50 {
            m.clear();
        }
        m.insert(path_s.clone(), Info { layers, size, units, dims });
    }
    if !drawn {
        // Every layer hidden: an empty page.
        if !used.is_empty() && used.iter().all(|l| is_hidden(&path_s, l)) {
            let mut pix = Pixmap::new(px.max(400), (px.max(400) as f32 * 0.6) as u32)?;
            pix.fill(Color::WHITE);
            return Some(egui::ColorImage::from_rgba_premultiplied([pix.width() as usize, pix.height() as usize], pix.data()));
        }
        // No geometry we can draw: the thumbnail some programs save in the header.
        let img = drawing.thumbnail.as_ref()?.to_rgba8();
        let (w, h) = img.dimensions();
        return Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()));
    }
    // A landscape page, white, with a margin; the drawing fitted inside.
    let (dw, dh) = ((x1 - x0).max(1e-9), (y1 - y0).max(1e-9));
    let w = px.max(400);
    let h = ((w as f64 * (dh / dw)).clamp(w as f64 * 0.4, w as f64 * 1.5)) as u32;
    let margin = w as f64 * 0.04;
    let scale = ((w as f64 - 2.0 * margin) / dw).min((h as f64 - 2.0 * margin) / dh);
    let ox = (w as f64 - dw * scale) / 2.0;
    let oy = (h as f64 - dh * scale) / 2.0;
    let mut pix = Pixmap::new(w, h)?;
    pix.fill(Color::WHITE);
    let stroke = Stroke { width: (w as f32 / 450.0).max(1.5), ..Default::default() };
    // One path per colour, so each layer keeps its colour.
    let mut by_color: Vec<([u8; 3], PathBuilder)> = Vec::new();
    for Shape::Poly(p, closed, rgb) in &shapes {
        let i = match by_color.iter().position(|(c, _)| c == rgb) {
            Some(i) => i,
            None => {
                by_color.push((*rgb, PathBuilder::new()));
                by_color.len() - 1
            }
        };
        let pb = &mut by_color[i].1;
        let mut first = true;
        for &(x, y) in p {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            // DXF y grows upwards, the image downwards.
            let (sx, sy) = ((ox + (x - x0) * scale) as f32, (h as f64 - (oy + (y - y0) * scale)) as f32);
            if first {
                pb.move_to(sx, sy);
                first = false;
            } else {
                pb.line_to(sx, sy);
            }
        }
        if *closed && !first {
            pb.close();
        }
    }
    for (rgb, pb) in by_color {
        let Some(path) = pb.finish() else { continue };
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
        paint.anti_alias = true;
        pix.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
    let _ = FillRule::Winding;
    Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], pix.data()))
}

/// The preview picture AutoCAD stores in a DWG file (R13 and later): the
/// "image seeker" at byte 0x0D points to a list of BMP, WMF or PNG images.
fn dwg_preview(path: &str) -> Option<egui::ColorImage> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 0x20 || &data[..2] != b"AC" {
        return None;
    }
    let u32_at = |o: usize| data.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let start = u32_at(0x0D)?;
    // 16-byte sentinel, overall size (4), number of entries (1).
    let count = *data.get(start + 20)? as usize;
    let mut pos = start + 21;
    let mut best: Option<(u8, usize, usize)> = None;
    for _ in 0..count.min(8) {
        let code = *data.get(pos)?;
        let (at, size) = (u32_at(pos + 1)?, u32_at(pos + 5)?);
        pos += 9;
        // PNG is best, then BMP; the header and WMF entries are skipped.
        if (code == 6 || code == 2) && best.is_none_or(|b| b.0 != 6) {
            best = Some((code, at, size));
        }
    }
    let (code, at, size) = best?;
    let bytes = data.get(at..at.checked_add(size)?)?;
    let img = if code == 6 {
        image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?
    } else {
        // A DIB without the file header: add one.
        let header_len = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        let bits = u16::from_le_bytes(bytes.get(14..16)?.try_into().ok()?) as usize;
        let colors = u32::from_le_bytes(bytes.get(32..36)?.try_into().ok()?) as usize;
        let palette = if bits <= 8 { (if colors == 0 { 1 << bits } else { colors }) * 4 } else { 0 };
        let offset = 14 + header_len + palette;
        let mut bmp = Vec::with_capacity(14 + bytes.len());
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&((14 + bytes.len()) as u32).to_le_bytes());
        bmp.extend_from_slice(&[0, 0, 0, 0]);
        bmp.extend_from_slice(&(offset as u32).to_le_bytes());
        bmp.extend_from_slice(bytes);
        image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?
    };
    // Small pictures (often 180 px) are enlarged so the pane is filled.
    let img = if img.width() < 600 { img.resize(img.width() * 3, img.height() * 3, image::imageops::FilterType::CatmullRom) } else { img };
    let img = img.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn draws_a_dxf() {
        let dir = std::env::temp_dir().join(format!("scovo-dxf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = dxf::Drawing::new();
        d.add_entity(dxf::entities::Entity::new(dxf::entities::EntityType::Line(dxf::entities::Line::new(dxf::Point::new(0.0, 0.0, 0.0), dxf::Point::new(100.0, 50.0, 0.0)))));
        d.add_entity(dxf::entities::Entity::new(dxf::entities::EntityType::Circle(dxf::entities::Circle::new(dxf::Point::new(50.0, 25.0, 0.0), 20.0))));
        let f = dir.join("prova.dxf");
        d.save_file(&f).unwrap();
        let img = super::render(&f.to_string_lossy(), 800).expect("drawn");
        assert!(img.width() >= 400);
        // Some dark pixels: the lines are there.
        assert!(img.pixels().iter().filter(|c| c.r() < 100).count() > 200);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
