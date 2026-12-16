//! Technical drawings in the preview, like a page: DXF files are drawn
//! from their geometry (lines, circles, arcs, polylines, ellipses,
//! splines, also inside blocks), DWG files show the preview image that
//! AutoCAD saves inside them. Pure Rust, nothing to install.

use resvg::tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub const EXTS: &[&str] = &["dxf", "dwg"];

pub fn render(path: &str, px: u32) -> Option<egui::ColorImage> {
    if path.to_lowercase().ends_with(".dwg") {
        dwg_preview(path)
    } else {
        dxf(path, px)
    }
}

/// A shape in drawing units.
enum Shape {
    Poly(Vec<(f64, f64)>, bool),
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

fn shapes_of(e: &dxf::entities::EntityType, out: &mut Vec<Shape>, drawing: &dxf::Drawing, depth: u32) {
    use dxf::entities::EntityType as T;
    match e {
        T::Line(l) => out.push(Shape::Poly(vec![(l.p1.x, l.p1.y), (l.p2.x, l.p2.y)], false)),
        T::Circle(c) => out.push(Shape::Poly(arc_points(c.center.x, c.center.y, c.radius, c.radius, 0.0, 0.0, std::f64::consts::TAU), true)),
        T::Arc(a) => out.push(Shape::Poly(arc_points(a.center.x, a.center.y, a.radius, a.radius, 0.0, a.start_angle.to_radians(), a.end_angle.to_radians()), false)),
        T::Ellipse(el) => {
            let (mx, my) = (el.major_axis.x, el.major_axis.y);
            let rx = (mx * mx + my * my).sqrt();
            let ry = rx * el.minor_axis_ratio;
            out.push(Shape::Poly(arc_points(el.center.x, el.center.y, rx, ry, my.atan2(mx), el.start_parameter, el.end_parameter), false));
        }
        T::LwPolyline(p) => {
            let pts: Vec<(f64, f64, f64)> = p.vertices.iter().map(|v| (v.x, v.y, v.bulge)).collect();
            let closed = p.is_closed();
            out.push(Shape::Poly(bulged(&pts, closed), closed));
        }
        T::Polyline(p) => {
            let pts: Vec<(f64, f64, f64)> = p.vertices().map(|v| (v.location.x, v.location.y, v.bulge)).collect();
            let closed = p.is_closed();
            out.push(Shape::Poly(bulged(&pts, closed), closed));
        }
        T::Spline(s) => {
            let pts: Vec<(f64, f64)> = if s.fit_points.len() >= 2 { s.fit_points.iter().map(|p| (p.x, p.y)).collect() } else { s.control_points.iter().map(|p| (p.x, p.y)).collect() };
            if pts.len() >= 2 {
                out.push(Shape::Poly(pts, false));
            }
        }
        T::Solid(s) => out.push(Shape::Poly(vec![(s.first_corner.x, s.first_corner.y), (s.second_corner.x, s.second_corner.y), (s.fourth_corner.x, s.fourth_corner.y), (s.third_corner.x, s.third_corner.y)], true)),
        T::Insert(ins) if depth < 4 => {
            // A block placed in the drawing: its entities, moved, scaled and rotated.
            let Some(block) = drawing.blocks().find(|b| b.name == ins.name) else { return };
            let mut inner = Vec::new();
            for be in &block.entities {
                shapes_of(&be.specific, &mut inner, drawing, depth + 1);
            }
            let (s, c) = ins.rotation.to_radians().sin_cos();
            let (bx, by) = (block.base_point.x, block.base_point.y);
            for Shape::Poly(pts, closed) in inner {
                let moved = pts
                    .into_iter()
                    .map(|(x, y)| {
                        let (x, y) = ((x - bx) * ins.x_scale_factor, (y - by) * ins.y_scale_factor);
                        (ins.location.x + x * c - y * s, ins.location.y + x * s + y * c)
                    })
                    .collect();
                out.push(Shape::Poly(moved, closed));
            }
        }
        _ => {}
    }
}

fn dxf(path: &str, px: u32) -> Option<egui::ColorImage> {
    // The parser is strict and old files are not: never let it take Scovo down.
    let path = path.to_string();
    let drawing = std::panic::catch_unwind(move || dxf::Drawing::load_file(&path).ok()).ok().flatten()?;
    let mut shapes = Vec::new();
    for e in drawing.entities() {
        shapes_of(&e.specific, &mut shapes, &drawing, 0);
    }
    let pts = shapes.iter().flat_map(|Shape::Poly(p, _)| p.iter()).filter(|(x, y)| x.is_finite() && y.is_finite());
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if shapes.is_empty() || x1 <= x0 && y1 <= y0 {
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
    let mut paint = Paint::default();
    paint.set_color_rgba8(30, 30, 36, 255);
    paint.anti_alias = true;
    let stroke = Stroke { width: (w as f32 / 450.0).max(1.5), ..Default::default() };
    let mut pb = PathBuilder::new();
    for Shape::Poly(p, closed) in &shapes {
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
    let path = pb.finish()?;
    pix.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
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
