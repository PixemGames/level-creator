//! Keep the original bitmap metrics when possible. For missing glyphs, shape
//! the whole label with the editor's font chain so mixed scripts share a baseline.
use crate::assets::Assets;
use eframe::egui::{self, Color32, Mesh, Painter, Pos2, Rect, Vec2, vec2};
use std::{collections::HashMap, sync::OnceLock};
#[derive(Debug, Clone, Copy)]
struct Glyph {
    advance: f32,
    offset: Vec2,
    source: Rect,
}
pub(super) struct BitmapFont {
    height: f32,
    baseline: f32,
    glyphs: HashMap<char, Glyph>,
    name: &'static str,
    png: &'static [u8],
}
fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let start = line.find(&format!("{name}=\""))? + name.len() + 2;
    line[start..].split('"').next()
}
fn numbers(text: &str) -> Vec<f32> {
    text.split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect()
}
fn decode(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find(';') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let entity = &rest[start + 1..start + end];
        let decoded = match entity {
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            _ => entity
                .strip_prefix("#x")
                .and_then(|s| u32::from_str_radix(s, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|s| s.parse().ok()))
                .and_then(char::from_u32),
        };
        if let Some(c) = decoded {
            out.push(c)
        } else {
            out.push_str(&rest[start..=start + end])
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}
impl BitmapFont {
    fn parse(xml: &str, name: &'static str, png: &'static [u8]) -> Self {
        let header = xml.lines().find(|l| l.starts_with("<Font")).unwrap_or("");
        let height = attr(header, "height")
            .and_then(|s| s.parse().ok())
            .unwrap_or(13.);
        let mut glyphs = HashMap::new();
        for line in xml.lines().filter(|l| l.trim_start().starts_with("<Char ")) {
            let Some(code) = attr(line, "code")
                .map(decode)
                .and_then(|s| s.chars().next())
            else {
                continue;
            };
            let rect = numbers(attr(line, "rect").unwrap_or(""));
            let offset = numbers(attr(line, "offset").unwrap_or(""));
            if rect.len() != 4 || offset.len() != 2 {
                continue;
            }
            glyphs.insert(
                code,
                Glyph {
                    advance: attr(line, "width")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(rect[2]),
                    offset: vec2(offset[0], offset[1]),
                    source: Rect::from_min_size([rect[0], rect[1]].into(), vec2(rect[2], rect[3])),
                },
            );
        }
        let padding = glyphs.get(&' ').map_or(0., |g| g.source.height() * 0.5);
        let baseline = ['A', 'a', '0']
            .iter()
            .find_map(|c| glyphs.get(c))
            .map_or(height - 2. - padding, |g| {
                g.offset.y + g.source.height() - padding
            });
        Self {
            height,
            baseline,
            glyphs,
            name,
            png,
        }
    }
    fn layout(&self, text: &str, max_width: f32) -> (Vec2, Vec<(Vec2, Glyph)>) {
        let mut placed = Vec::with_capacity(text.chars().count());
        let size = self.flow(text, max_width, |pos, glyph| placed.push((pos, glyph)));
        (size, placed)
    }

    fn measure(&self, text: &str, max_width: f32) -> Vec2 {
        self.flow(text, max_width, |_, _| {})
    }

    // Heaps Text.splitRawText: break at spaces/CJK, never in a Latin word.
    // The break space is discarded; CJK punctuation stays with the prior glyph.
    fn flow(&self, text: &str, max_width: f32, mut place: impl FnMut(Vec2, Glyph)) -> Vec2 {
        let mut chars = text.chars().filter(|c| *c != '\r');
        let glyph = |c| {
            self.glyphs
                .get(&c)
                .or_else(|| self.glyphs.get(&'?'))
                .copied()
        };
        let advance = |c| {
            if c == '\n' {
                0.
            } else {
                glyph(c).map_or(0., |g| g.advance)
            }
        };
        let space = |c| matches!(c, ' ' | '\u{3000}');
        let breaker =
            |c| space(c) || matches!(c as u32,11904..=42191|63744..=64255|131072..=262141);
        let complement = |c| {
            "ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻。，".contains(c)
        };
        let mut pen = Vec2::ZERO;
        let mut width = 0f32;
        while let Some(ch) = chars.next() {
            let mut newline = ch == '\n';
            let mut skip = newline;
            if max_width != f32::INFINITY
                && breaker(ch)
                && !chars.clone().next().is_some_and(complement)
            {
                let mut size = pen.x + advance(ch);
                let mut lookahead = chars.clone();
                while size <= max_width
                    && let Some(next) = lookahead.next()
                {
                    if space(next) || next == '\n' {
                        break;
                    }
                    size += advance(next);
                    // The upstream look-ahead uses k+1 after advancing k.
                    if breaker(next) && !lookahead.clone().nth(1).is_some_and(complement) {
                        break;
                    }
                }
                if size > max_width {
                    newline = true;
                    skip = space(ch);
                }
            }
            if !skip && let Some(g) = glyph(ch) {
                if g.source.is_positive() {
                    place(pen + g.offset, g);
                }
                pen.x += g.advance;
            }
            if newline {
                width = width.max(pen.x);
                pen.x = 0.;
                pen.y += self.height;
            }
        }
        vec2(
            width.max(pen.x),
            if text.is_empty() {
                0.
            } else {
                pen.y + self.height
            },
        )
    }
}
pub(super) fn regular(ctx: &egui::Context) -> (&'static BitmapFont, f32) {
    static TINY: OnceLock<BitmapFont> = OnceLock::new();
    static REGULAR: OnceLock<BitmapFont> = OnceLock::new();
    let dpi = ctx.pixels_per_point();
    if dpi <= 1. {
        (
            TINY.get_or_init(|| {
                BitmapFont::parse(
                    include_str!(
                        "../assets/bitmap_fonts/noto_sans_display_semicondensed_medium_12.xml"
                    ),
                    "font-12",
                    include_bytes!(
                        "../assets/bitmap_fonts/noto_sans_display_semicondensed_medium_12.png"
                    ),
                )
            }),
            1.,
        )
    } else {
        (
            REGULAR.get_or_init(|| {
                BitmapFont::parse(
                    include_str!(
                        "../assets/bitmap_fonts/noto_sans_display_semicondensed_medium_19.xml"
                    ),
                    "font-19",
                    include_bytes!(
                        "../assets/bitmap_fonts/noto_sans_display_semicondensed_medium_19.png"
                    ),
                )
            }),
            1. / dpi,
        )
    }
}
impl BitmapFont {
    fn fallback(
        &self,
        ctx: &egui::Context,
        text: &str,
        max_width: f32,
    ) -> Option<std::sync::Arc<egui::Galley>> {
        if text.is_ascii()
            || text
                .chars()
                .all(|c| c.is_control() || self.glyphs.contains_key(&c))
        {
            return None;
        }
        Some(ctx.fonts_mut(|fonts| {
            fonts.layout(
                text.to_owned(),
                egui::FontId::proportional(self.height),
                Color32::WHITE,
                max_width,
            )
        }))
    }
}

pub(super) fn measure(ctx: &egui::Context, text: &str, scale: f32, max_width: f32) -> Vec2 {
    let (font, dpi_scale) = regular(ctx);
    let scale = scale * dpi_scale;
    let width = max_width / scale.max(0.001);
    font.fallback(ctx, text, width)
        .map_or_else(|| font.measure(text, width), |g| g.size())
        * scale
}
// h2d.Text.getBoundsRec(forSize=true) uses the baseline for its last line.
pub(crate) fn measure_flow(ctx: &egui::Context, text: &str, scale: f32, max_width: f32) -> Vec2 {
    let (font, dpi_scale) = regular(ctx);
    let scale = scale * dpi_scale;
    if let Some(galley) = font.fallback(ctx, text, max_width / scale.max(0.001)) {
        return galley.size() * scale;
    }
    let mut size = font.measure(text, max_width / scale.max(0.001));
    if !text.is_empty() {
        size.y += font.baseline - font.height;
    }
    size * scale
}
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_rotated(
    ctx: &egui::Context,
    painter: &Painter,
    assets: &mut Assets,
    pos: Pos2,
    text: &str,
    color: Color32,
    scale: f32,
    max_width: f32,
    outline: bool,
    angle: f32,
) -> Vec2 {
    let (font, dpi_scale) = regular(ctx);
    paint_font(
        ctx,
        painter,
        assets,
        pos,
        text,
        color,
        scale * dpi_scale,
        max_width,
        outline.then_some(color),
        angle,
        font,
    )
}
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_field(
    ctx: &egui::Context,
    painter: &Painter,
    assets: &mut Assets,
    pos: Pos2,
    text: &str,
    color: Color32,
    scale: f32,
    max_width: f32,
    outline: Option<Color32>,
) -> Vec2 {
    let (font, dpi_scale) = regular(ctx);
    paint_font(
        ctx,
        painter,
        assets,
        pos,
        text,
        color,
        scale * dpi_scale,
        max_width,
        outline,
        0.,
        font,
    )
}

fn title_font() -> &'static BitmapFont {
    static TITLE: OnceLock<BitmapFont> = OnceLock::new();
    TITLE.get_or_init(|| {
        BitmapFont::parse(
            include_str!(
                "../assets/bitmap_fonts/noto_sans_display_semicondensed_extralight_90.xml"
            ),
            "font-title-90",
            include_bytes!(
                "../assets/bitmap_fonts/noto_sans_display_semicondensed_extralight_90.png"
            ),
        )
    })
}
pub(super) fn title_measure(ctx: &egui::Context, text: &str) -> Vec2 {
    title_font()
        .fallback(ctx, text, f32::INFINITY)
        .map_or_else(|| title_font().measure(text, f32::INFINITY), |g| g.size())
}
pub(super) fn title_paint(
    ctx: &egui::Context,
    painter: &Painter,
    assets: &mut Assets,
    pos: Pos2,
    text: &str,
    color: Color32,
    scale: f32,
) {
    paint_font(
        ctx,
        painter,
        assets,
        pos,
        text,
        color,
        scale,
        f32::INFINITY,
        None,
        0.,
        title_font(),
    );
}
#[allow(clippy::too_many_arguments)]
fn paint_font(
    ctx: &egui::Context,
    painter: &Painter,
    assets: &mut Assets,
    pos: Pos2,
    text: &str,
    color: Color32,
    scale: f32,
    max_width: f32,
    outline: Option<Color32>,
    angle: f32,
    font: &BitmapFont,
) -> Vec2 {
    if let Some(galley) = font.fallback(ctx, text, max_width / scale.max(0.001)) {
        let size = galley.size() * scale;
        let mut shape = egui::epaint::TextShape::new(Pos2::ZERO, galley, color).with_angle(angle);
        shape.transform(egui::emath::TSTransform::new(pos.to_vec2(), scale));
        if let Some(edge) = outline {
            for offset in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
                let mut border = shape.clone().with_override_text_color(edge);
                border.pos += offset;
                painter.add(border);
            }
        }
        painter.add(shape.with_override_text_color(color));
        return size;
    }
    let (size, glyphs) = font.layout(text, max_width / scale.max(0.001));
    let Some(texture) = assets.builtin(ctx, font.name, font.png) else {
        return size * scale;
    };
    let mut mesh = Mesh::with_texture(texture.id());
    let offsets: &[[f32; 2]] = if outline.is_some() {
        &[
            [-1., -1.],
            [0., -1.],
            [1., -1.],
            [-1., 0.],
            [1., 0.],
            [-1., 1.],
            [0., 1.],
            [1., 1.],
            [0., 0.],
        ]
    } else {
        &[[0., 0.]]
    };
    let (sin, cos) = angle.sin_cos();
    for (pass, off) in offsets.iter().enumerate() {
        let tint = if pass + 1 == offsets.len() {
            color
        } else {
            Color32::from_rgba_unmultiplied(
                (outline.unwrap_or(color).r() as f32 * 0.34) as u8,
                (outline.unwrap_or(color).g() as f32 * 0.34) as u8,
                (outline.unwrap_or(color).b() as f32 * 0.34) as u8,
                (outline.unwrap_or(color).a() as f32 * 0.6) as u8,
            )
        };
        for (offset, glyph) in &glyphs {
            let min = *offset * scale + vec2(off[0], off[1]);
            let max = min + glyph.source.size() * scale;
            let base = mesh.vertices.len() as u32;
            let corners = [min, vec2(max.x, min.y), max, vec2(min.x, max.y)];
            let uv = Rect::from_min_max(
                (glyph.source.min.to_vec2() / texture.size_vec2()).to_pos2(),
                (glyph.source.max.to_vec2() / texture.size_vec2()).to_pos2(),
            );
            for (corner, uv) in corners.into_iter().zip([
                uv.left_top(),
                uv.right_top(),
                uv.right_bottom(),
                uv.left_bottom(),
            ]) {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: pos
                        + vec2(
                            corner.x * cos - corner.y * sin,
                            corner.x * sin + corner.y * cos,
                        ),
                    uv,
                    color: tint,
                });
            }
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    size * scale
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "manual field label measurement benchmark"]
    fn benchmark_field_label_measurement() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let ctx = egui::Context::default();
        let labels = [
            "",
            "128",
            "EditorName",
            "Actor 1, Actor 2, Actor 3",
            "The long name of a field with spaces and\na second line",
        ];
        let mut times = [Duration::ZERO; 5];
        regular(&ctx);
        for sample in &mut times {
            let start = Instant::now();
            for _ in 0..1000 {
                for label in labels {
                    black_box(measure_flow(&ctx, black_box(label), 1., 72.));
                }
            }
            *sample = start.elapsed();
        }
        times.sort_unstable();
        eprintln!("5000 field label measurements: median {:?}", times[2]);
    }

    #[test]
    fn flow_wrap_preserves_breaks_and_glyph_positions() {
        let ctx = egui::Context::default();
        let (font, _) = regular(&ctx);
        for (s, width, expected, origins) in [
            (
                "A A\r\nBB A",
                16.,
                [14., 52.],
                &[[0., 4.], [0., 17.], [0., 30.], [7., 30.], [0., 43.]][..],
            ),
            (" A  A ", 10., [10., 39.], &[[3., 4.], [3., 17.]]),
            (
                "甲乙，丙",
                10.,
                [20., 26.],
                &[[-1., 4.], [4., 4.], [9., 4.], [14., 4.]],
            ),
            ("A\u{3000}A", 7., [7., 26.], &[[0., 4.], [0., 17.]]),
            ("A\n\nA", 7., [7., 39.], &[[0., 4.], [0., 30.]]),
            ("\r", 1., [0., 13.], &[]),
            ("", 1., [0., 0.], &[]),
        ] {
            let (size, positions) = font.layout(s, width);
            assert_eq!(size, Vec2::from(expected), "{s:?}");
            assert_eq!(font.measure(s, width), size);
            assert_eq!(
                positions
                    .iter()
                    .map(|(p, _)| [p.x, p.y])
                    .collect::<Vec<_>>(),
                origins,
                "{s:?}"
            );
        }
    }

    #[test]
    fn original_xml_metrics_and_entities_are_preserved() {
        let f = BitmapFont::parse(
            include_str!("../assets/bitmap_fonts/noto_sans_display_semicondensed_medium_12.xml"),
            "test",
            &[],
        );
        let a = f.glyphs[&'A'];
        assert_eq!(a.advance, 7.);
        assert_eq!(a.offset, vec2(0., 4.));
        assert_eq!(
            a.source,
            Rect::from_min_size([208., 2.].into(), vec2(7., 9.))
        );
        assert!(f.glyphs.contains_key(&'&'));
        assert_eq!(f.layout("A A\nAA", 100.).0, vec2(17., 26.));
    }
    #[test]
    fn heaps_wraps_at_words_and_allows_unbroken_words_to_overflow() {
        let f = BitmapFont::parse(
            include_str!("../assets/bitmap_fonts/noto_sans_display_semicondensed_medium_12.xml"),
            "test",
            &[],
        );
        let (size, glyphs) = f.layout("AAAA", 14.);
        assert_eq!(size, vec2(28., 13.));
        assert_eq!(f.layout("AA AA", 20.).0, vec2(14., 26.));
        assert_eq!(glyphs.len(), 4);
    }
}
