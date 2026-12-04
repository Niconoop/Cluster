//! Was über der Karte liegt (Tacho und TruckPlay): Symbole, Blitzer, Städtenamen, andere Fahrzeuge, eigener Lkw.
//! Gezeichnet mit Direct2D über das Bild der Karte, an (x0, y0).

use crate::native_gfx::{Canvas, Color, Family, Font};

use super::Output;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OwnMarker {
    #[default]
    Edge,
    Puck,
    Truck,
    Radar,
}

impl OwnMarker {
    pub fn parse(s: &str) -> Self {
        match s {
            "puck" => Self::Puck,
            "truck" => Self::Truck,
            "radar" => Self::Radar,
            _ => Self::Edge,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayerMarker {
    #[default]
    DotNose,
    Arrow,
    Dot,
    Classic,
}

impl PlayerMarker {
    pub fn parse(s: &str) -> Self {
        match s {
            "arrow" => Self::Arrow,
            "dot" => Self::Dot,
            "classic" => Self::Classic,
            _ => Self::DotNose,
        }
    }
}

pub fn draw(c: &mut Canvas, out: &Output, x0: f32, y0: f32, accent: Color) {
    draw_styled(c, out, x0, y0, accent, OwnMarker::default(), PlayerMarker::default(), 0.62);
}

pub fn draw_styled(c: &mut Canvas, out: &Output, x0: f32, y0: f32, accent: Color, own_style: OwnMarker, player_style: PlayerMarker, own_scale: f32) {
    // Konvoi: grüner Punkt mit Namen darüber
    let font = Font::new(Family::Inter, 600, 11.0);
    for (x, y, name) in &out.convoy {
        let (cx, cy) = (x0 + x, y0 + y);
        c.circle(cx, cy, 9.0, Color::rgb(255, 255, 255));
        c.circle(cx, cy, 7.0, Color::rgb(0x22, 0xc5, 0x5e));
        let tw = c.g.text_width(name, &font);
        c.rrect(cx - tw / 2.0 - 7.0, cy - 33.0, tw + 14.0, 18.0, 9.0, Color::rgba(20, 22, 27, 0.9));
        c.text_at(name, &font, cx, cy - 20.0, 0.5, Color::rgb(255, 255, 255));
    }
    // Symbole (Tankstellen, Werkstätten, Firmen, Ampeln …)
    for (x, y, img, iw, ih) in &out.icons {
        c.image(img, x0 + x - iw / 2.0, y0 + y - ih / 2.0, *iw, *ih, 0.0, 1.0);
    }
    // Blitzer: roter Kreis mit weißem Rand und Kamera, darunter das Tempolimit
    let cam_font = Font::new(Family::Inter, 700, 13.0);
    for &(x, y, size, limit) in &out.cameras {
        let (cx, cy, s) = (x0 + x, y0 + y, size / 48.0);
        c.circle(cx, cy, 20.0 * s + 1.5 * s, Color::rgb(255, 255, 255));
        c.circle(cx, cy, 20.0 * s - 1.5 * s, Color::rgb(0xe1, 0x1d, 0x48));
        let (ox, oy) = (cx - 24.0 * s, cy - 24.0 * s);
        c.rrect(ox + 22.0 * s, oy + 34.0 * s, 4.0 * s, 5.0 * s, 1.0 * s, Color::rgb(255, 255, 255));
        c.rrect(ox + 14.0 * s, oy + 17.0 * s, 20.0 * s, 17.0 * s, 3.0 * s, Color::rgb(255, 255, 255));
        c.circle(ox + 21.0 * s, oy + 25.5 * s, 4.5 * s, Color::rgb(0xe1, 0x1d, 0x48));
        c.circle(ox + 21.0 * s, oy + 25.5 * s, 2.0 * s, Color::rgb(255, 255, 255));
        c.rrect(ox + 28.0 * s, oy + 20.0 * s, 4.0 * s, 4.0 * s, 1.0 * s, Color::rgb(0xfb, 0xbf, 0x24));
        if limit > 0 {
            let text = limit.to_string();
            let base = cy + size / 2.0 + 14.0;
            if let Some(t) = c.g.layout(&text, &cam_font, 0.0, 1) {
                let lx = cx - t.width * 0.5;
                let rim = Color::rgb(0xe1, 0x1d, 0x48);
                for (dx, dy) in [(-1.4, 0.0), (1.4, 0.0), (0.0, -1.4), (0.0, 1.4)] {
                    c.text(&t, lx + dx, base + dy, rim);
                }
                c.text(&t, lx, base, Color::rgb(255, 255, 255));
            }
        }
    }
    // Städtenamen mit Rand (Layout einmal je Name nachschlagen statt 9×)
    let (fg, halo) = if out.light { (Color::hex("#3c3c3a").unwrap(), Color::hex("#f4f1eb").unwrap()) } else { (Color::hex("#e3eaf3").unwrap(), Color::rgb(0, 0, 0)) };
    let font = Font::new(Family::Inter, 700, 15.0);
    for (x, y, text) in &out.labels {
        let (cx, base) = (x0 + x, y0 + y + 5.0);
        if let Some(t) = c.g.layout(text, &font, 0.0, 1) {
            let lx = cx - t.width * 0.5;
            for (dx, dy) in [(-1.4, 0.0), (1.4, 0.0), (0.0, -1.4), (0.0, 1.4)] {
                c.text(&t, lx + dx, base + dy, halo);
            }
            c.text(&t, lx, base, fg);
        }
    }
    let player_col = Color::rgb(0x00, 0x7a, 0xff);
    for &(x, y, rot) in &out.others {
        draw_player(c, x0 + x, y0 + y, rot, player_col, player_style);
    }
    if let Some((x, y, rot)) = out.own {
        draw_own(c, x0 + x, y0 + y, rot, accent, own_style, own_scale);
    }
}

/// Punkt (dx, dy) um `rot` Grad im Uhrzeigersinn um (cx, cy) drehen
fn rot_pt(cx: f32, cy: f32, dx: f32, dy: f32, s: f32, cs: f32) -> (f32, f32) {
    (cx + dx * cs - dy * s, cy + dx * s + dy * cs)
}

fn draw_player(c: &mut Canvas, cx: f32, cy: f32, rot: f32, color: Color, style: PlayerMarker) {
    let white = Color::rgb(255, 255, 255);
    let (s, cs) = rot.to_radians().sin_cos();
    let pt = |dx: f32, dy: f32| rot_pt(cx, cy, dx, dy, s, cs);
    match style {
        PlayerMarker::Dot => {
            c.circle(cx, cy, 7.5, white);
            c.circle(cx, cy, 5.5, color);
        }
        PlayerMarker::DotNose => {
            // Weißer Rand mit kleiner Richtungsspitze
            c.polygon(&[pt(0.0, -13.5), pt(5.5, -5.5), pt(-5.5, -5.5)], white);
            c.circle(cx, cy, 8.0, white);
            c.polygon(&[pt(0.0, -10.8), pt(3.8, -4.8), pt(-3.8, -4.8)], color);
            c.circle(cx, cy, 5.8, color);
        }
        PlayerMarker::Arrow => {
            let outer = [pt(0.0, -12.0), pt(9.0, 9.5), pt(0.0, 5.2), pt(-9.0, 9.5)];
            let inner = [pt(0.0, -9.2), pt(6.6, 7.2), pt(0.0, 3.8), pt(-6.6, 7.2)];
            c.polygon(&outer, white);
            c.polygon(&inner, color);
        }
        PlayerMarker::Classic => {
            let dark = Color::rgb(0x05, 0x07, 0x0f);
            c.polygon(&[pt(0.0, -16.0), pt(7.0, -6.5), pt(-7.0, -6.5)], white);
            c.circle(cx, cy, 10.5, white);
            c.polygon(&[pt(0.0, -14.2), pt(5.8, -6.0), pt(-5.8, -6.0)], dark);
            c.circle(cx, cy, 9.0, dark);
            c.polygon(&[pt(0.0, -11.8), pt(4.5, -5.5), pt(-4.5, -5.5)], color);
            c.circle(cx, cy, 7.5, color);
            c.circle(cx, cy, 2.5, white);
            let (x1, y1) = pt(0.0, -10.5);
            let (x2, y2) = pt(0.0, -1.0);
            c.line(x1, y1, x2, y2, 1.8, white, true);
        }
    }
}

fn draw_own(c: &mut Canvas, cx: f32, cy: f32, rot: f32, accent: Color, style: OwnMarker, scale: f32) {
    let white = Color::rgb(255, 255, 255);
    let (s, cs) = rot.to_radians().sin_cos();
    let pt64 = |px: f32, py: f32, k: f32| rot_pt(cx, cy, (px - 32.0) * scale * k, (py - 34.0) * scale * k, s, cs);
    let u = scale / 0.62;
    match style {
        OwnMarker::Edge => {
            // Pfeil wie das Kartensymbol „edge“ (64er Raster, Spitze oben), in Fahrtrichtung gedreht
            let arrow = |k: f32| vec![pt64(32.0, 6.0, k), pt64(54.0, 56.0, k), pt64(32.0, 45.0, k), pt64(10.0, 56.0, k)];
            c.polygon(&arrow(1.22), white);
            c.polygon(&arrow(1.0), accent);
            c.polygon(&[pt64(32.0, 7.0, 1.0), pt64(53.0, 55.0, 1.0), pt64(32.0, 44.5, 1.0)], Color::rgba(0, 0, 0, 0.24));
        }
        OwnMarker::Puck => {
            // Richtungsfächer + weißer Ring + Akzent-Punkt
            let cone = [
                rot_pt(cx, cy, 0.0, 0.0, s, cs),
                rot_pt(cx, cy, -12.0 * u, -19.0 * u, s, cs),
                rot_pt(cx, cy, -5.0 * u, -22.5 * u, s, cs),
                rot_pt(cx, cy, 5.0 * u, -22.5 * u, s, cs),
                rot_pt(cx, cy, 12.0 * u, -19.0 * u, s, cs),
            ];
            c.polygon(&cone, accent.alpha(0.35));
            c.circle(cx, cy, 10.5 * u, white);
            c.circle(cx, cy, 7.5 * u, accent);
        }
        OwnMarker::Truck => {
            // Sattelzug von oben (64er Raster wie playerMarkers.ts)
            let outline = Color::rgb(0x0b, 0x12, 0x20);
            let trailer = Color::rgb(0xee, 0xf2, 0xf7);
            let rect = |x0: f32, y0: f32, x1: f32, y1: f32| vec![pt64(x0, y0, 1.0), pt64(x1, y0, 1.0), pt64(x1, y1, 1.0), pt64(x0, y1, 1.0)];
            // Auflieger
            c.polygon(&rect(20.0, 23.0, 44.0, 61.0), outline);
            c.polygon(&rect(21.5, 24.5, 42.5, 59.5), trailer);
            c.polygon(&rect(29.0, 28.0, 35.0, 56.0), accent);
            // Kupplung
            c.polygon(&rect(29.5, 19.0, 34.5, 26.0), outline);
            // Zugmaschine
            c.polygon(&rect(18.0, 2.5, 46.0, 23.5), white);
            c.polygon(&rect(20.5, 4.5, 43.5, 21.5), accent);
            // Windschutzscheibe
            c.polygon(&rect(24.5, 8.0, 39.5, 13.0), white.alpha(0.82));
        }
        OwnMarker::Radar => {
            let dark = Color::rgba(0x0a, 0x0e, 0x16, 0.90);
            c.circle(cx, cy, 16.5 * u, dark);
            c.stroke_circle(cx, cy, 16.5 * u, 2.2 * u, accent);
            // Spitze am Rand
            c.polygon(&[pt64(32.0, 1.0, 1.0), pt64(39.0, 9.0, 1.0), pt64(25.0, 9.0, 1.0)], accent);
            // Weißer Pfeil innen
            c.polygon(&[pt64(32.0, 15.0, 1.0), pt64(45.0, 48.0, 1.0), pt64(32.0, 41.0, 1.0), pt64(19.0, 48.0, 1.0)], white);
        }
    }
}
