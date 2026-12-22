//! The SVG writer: a scene in, bytes out.

use std::sync::Arc;
use prelum_box::print_scaled;
use prelum_scene::{Colour, Font, FontId, Op, PlacedGlyph, Scene, SourceSpan};
use prelum_svg::{char_for, write, write_outlines, Error, Glyphs};
use prelum_type1::{Path, Segment};

/// One point, in scaled points.
const PT: i32 = 65_536;

fn font(name: &[u8], size: i32) -> Font {
    Font {
        name: name.to_vec().into_boxed_slice(),
        size,
        shift: 0,
    }
}

/// A one-page scene with the given ops.
fn scene(fonts: Vec<Font>, ops: Vec<Op>, width: i32, height: i32) -> Scene {
    let mut scene = Scene::default();
    for font in fonts {
        scene.add_font(font);
    }
    for op in ops {
        scene.push(op);
    }
    scene.push(Op::PageBreak {
        width,
        height,
        span: SourceSpan::SYNTHETIC,
    });
    scene
}

/// A text op in font zero.
fn text(x: i32, y: i32, codes: &[u32], advance: i32) -> Op {
    Op::Text {
        x,
        y,
        font: FontId(0),
        width: advance * i32::try_from(codes.len()).unwrap_or(0),
        glyphs: codes
            .iter()
            .map(|&code| PlacedGlyph {
                code,
                advance,
                ..PlacedGlyph::default()
            })
            .collect(),
        text: None,
        matrix: None,
        colour: Colour::Gray(0),
        opacity: 1.0,
        span: SourceSpan::SYNTHETIC,
    }
}

/// A text op turned by a matrix, the way a rotated picture's text is.
fn turned(x: i32, y: i32, matrix: [f64; 6]) -> Op {
    let mut op = text(x, y, &[u32::from(b'A')], PT);
    if let Op::Text { matrix: at, .. } = &mut op {
        *at = Some(Box::new(matrix));
    }
    op
}

fn render(scene: &Scene) -> String {
    let mut out = String::new();
    write(scene, &mut out).expect("the scene writes");
    out
}

#[test]
fn rule_success_the_writer_does_not_measure() {
    // The same scene writes the same bytes, and a scene with no fonts at all
    // still writes: nothing in the writer reaches for a font table.
    let s = scene(vec![], vec![text(0, 0, &[u32::from(b'a')], 10)], PT, PT);
    assert_eq!(render(&s), render(&s));
    assert!(render(&s).contains(">a</text>"));
}

#[cfg(feature = "dvisvgm-paths")]
#[test]
fn rule_success_a_path_is_shortened_the_way_dvisvgm_shortens_it() {
    // A segment along one axis is `H` or `V`, a cubic that mirrors the last
    // control point is `S`, and a number loses its trailing zeros -- the
    // spelling dvisvgm writes, which is what makes a pixel comparison a
    // comparison of drawings rather than of text.
    use prelum_scene::{Colour, Paint};
    let s = scene(vec![], vec![path(Paint::Stroke, Colour::Rgb(255, 0, 0))], PT, PT);
    let svg = render(&s);
    // The test path is a line along x, a line along y and a curve whose
    // first control point mirrors the last one's second.
    assert!(svg.contains('H'), "a horizontal segment is H: {svg}");
    assert!(svg.contains('V'), "a vertical segment is V: {svg}");
    assert!(!svg.contains("4.981320"), "trailing zeros are trimmed: {svg}");
}

#[test]
fn rule_success_a_rule_is_a_filled_rect() {
    let s = scene(
        vec![],
        vec![Op::Rect {
            x: 0,
            y: PT,
            width: 10 * PT,
            height: PT / 2,
            colour: prelum_scene::Colour::Gray(0),
            turn: None,
            opacity: 1.0,
            span: SourceSpan::SYNTHETIC,
        }],
        10 * PT,
        2 * PT,
    );
    // One TeX point is 1.00375 big points, and the SVG's `pt` is the big one.
    let rect = r##"  <rect x="0.000000" y="0.996264" width="9.962640" height="0.498132" fill="#000000"/>"##;
    assert!(render(&s).contains(rect));
}

#[test]
fn a_tiled_fill_refers_to_a_pattern() {
    let s = scene(
        vec![],
        vec![Op::Path {
            start: prelum_scene::Point { x: 0, y: 0 },
            segments: vec![
                prelum_scene::Segment::Line(prelum_scene::Point { x: 10 * PT, y: 0 }),
                prelum_scene::Segment::Line(prelum_scene::Point {
                    x: 10 * PT,
                    y: 10 * PT,
                }),
                prelum_scene::Segment::Close,
            ],
            paint: prelum_scene::Paint::Fill,
            colour: prelum_scene::Colour::Gray(0),
            width: 0,
            dash: Vec::new(),
            join: 0,
            cap: 0,
            miter: 10.0,
            opacity: 1.0,
            shading: None,
            tiling: Some(Box::new(prelum_scene::Tiling {
                bbox: [
                    prelum_scene::Point { x: 0, y: 0 },
                    prelum_scene::Point { x: PT, y: PT },
                ],
                matrix: [1.0, 0.0, 0.0, -1.0, 0.0, PT as f64],
                xstep: PT,
                ystep: PT,
                pdf_space: false,
                tile: vec![prelum_scene::TileShape {
                    start: prelum_scene::Point { x: 0, y: 0 },
                    segments: vec![prelum_scene::Segment::Line(prelum_scene::Point {
                        x: PT,
                        y: 0,
                    })],
                    paint: prelum_scene::Paint::Stroke,
                    colour: prelum_scene::Colour::Gray(0),
                    width: 0,
                    join: 0,
                    miter: 10.0,
                    opacity: 1.0,
                }],
            })),
            blend: None,
            mask: None,
            span: SourceSpan::SYNTHETIC,
        }],
        10 * PT,
        10 * PT,
    );
    let svg = render(&s);
    assert!(svg.contains("<pattern id=\"tile"), "{svg}");
    assert!(svg.contains("fill=\"url(#tile"), "{svg}");
}

#[test]
fn generated_ids_start_over_for_each_document() {
    let shaded = Op::Path {
        start: prelum_scene::Point { x: 0, y: 0 },
        segments: vec![
            prelum_scene::Segment::Line(prelum_scene::Point { x: 10 * PT, y: 0 }),
            prelum_scene::Segment::Line(prelum_scene::Point {
                x: 10 * PT,
                y: 10 * PT,
            }),
            prelum_scene::Segment::Close,
        ],
        paint: prelum_scene::Paint::Fill,
        colour: Colour::Gray(0),
        width: 0,
        dash: Vec::new(),
        join: 0,
        cap: 0,
        miter: 10.0,
        opacity: 1.0,
        shading: Some(Box::new(prelum_scene::Shading::Linear {
            from: prelum_scene::Point { x: 0, y: 0 },
            to: prelum_scene::Point { x: 10 * PT, y: 0 },
            stops: vec![(0.0, Colour::Gray(0)), (1.0, Colour::Gray(255))],
        })),
        tiling: None,
        blend: None,
        mask: None,
        span: SourceSpan::SYNTHETIC,
    };
    let tiled = Op::Path {
        start: prelum_scene::Point { x: 0, y: 0 },
        segments: vec![
            prelum_scene::Segment::Line(prelum_scene::Point { x: 10 * PT, y: 0 }),
            prelum_scene::Segment::Close,
        ],
        paint: prelum_scene::Paint::Fill,
        colour: Colour::Gray(0),
        width: 0,
        dash: Vec::new(),
        join: 0,
        cap: 0,
        miter: 10.0,
        opacity: 1.0,
        shading: None,
        tiling: Some(Box::new(prelum_scene::Tiling {
            bbox: [
                prelum_scene::Point { x: 0, y: 0 },
                prelum_scene::Point { x: PT, y: PT },
            ],
            matrix: [1.0, 0.0, 0.0, -1.0, 0.0, PT as f64],
            xstep: PT,
            ystep: PT,
            pdf_space: false,
            tile: vec![prelum_scene::TileShape {
                start: prelum_scene::Point { x: 0, y: 0 },
                segments: vec![prelum_scene::Segment::Line(prelum_scene::Point {
                    x: PT,
                    y: 0,
                })],
                paint: prelum_scene::Paint::Stroke,
                colour: Colour::Gray(0),
                width: 0,
                join: 0,
                miter: 10.0,
                opacity: 1.0,
            }],
        })),
        blend: None,
        mask: None,
        span: SourceSpan::SYNTHETIC,
    };
    let s = scene(vec![], vec![shaded, tiled], 10 * PT, 10 * PT);
    let first = render(&s);
    let second = render(&s);
    assert_eq!(first, second, "writer ids are per document, not process");
    assert!(first.contains("id=\"shade1\""), "{first}");
    assert!(first.contains("id=\"tile1\""), "{first}");
}

#[test]
fn a_pdf_tile_is_repeated_into_its_neighbours() {
    // A PDF pattern's `/BBox` may exceed its step, so the paint of the
    // neighbouring cells lands in this one; the pattern therefore carries
    // the tile at the four cell corners around the origin.
    fn painted(pdf_space: bool) -> String {
        let tile = prelum_scene::TileShape {
            start: prelum_scene::Point { x: 0, y: 0 },
            segments: vec![prelum_scene::Segment::Line(prelum_scene::Point {
                x: PT,
                y: 0,
            })],
            paint: prelum_scene::Paint::Stroke,
            colour: prelum_scene::Colour::Gray(0),
            width: 0,
            join: 0,
            miter: 10.0,
            opacity: 1.0,
        };
        let s = scene(
            vec![],
            vec![Op::Path {
                start: prelum_scene::Point { x: 0, y: 0 },
                segments: vec![prelum_scene::Segment::Line(prelum_scene::Point {
                    x: 10 * PT,
                    y: 0,
                })],
                paint: prelum_scene::Paint::Fill,
                colour: prelum_scene::Colour::Gray(0),
                width: 0,
                dash: Vec::new(),
                join: 0,
                cap: 0,
                miter: 10.0,
                opacity: 1.0,
                shading: None,
                tiling: Some(Box::new(prelum_scene::Tiling {
                    bbox: [
                        prelum_scene::Point { x: 0, y: 0 },
                        prelum_scene::Point { x: PT, y: PT },
                    ],
                    matrix: [1.0, 0.0, 0.0, -1.0, 0.0, PT as f64],
                    xstep: PT,
                    ystep: PT,
                    pdf_space,
                    tile: vec![tile],
                })),
                blend: None,
                mask: None,
                span: SourceSpan::SYNTHETIC,
            }],
            10 * PT,
            10 * PT,
        );
        render(&s)
    }
    let svg = painted(true);
    assert_eq!(svg.matches("translate(").count(), 3, "{svg}");
    let plain = painted(false);
    assert_eq!(plain.matches("translate(").count(), 0, "{plain}");
}

#[test]
fn rule_success_a_text_run_is_one_text_element() {
    let s = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![text(
            PT,
            2 * PT,
            &[u32::from(b'H'), u32::from(b'i')],
            5 * PT,
        )],
        PT,
        3 * PT,
    );
    let svg = render(&s);
    assert_eq!(svg.matches("<text ").count(), 1);
    assert!(svg.contains(">Hi</text>"));
    assert!(svg.contains(r#"font-family="cmr10""#));
    assert!(svg.contains(r#"font-size="9.962640""#));
    assert!(svg.contains(r#"x="0.996264" y="1.992528""#));
}

#[test]
fn rule_success_the_numbers_are_scaled_points() {
    // The same numbers the transcript prints, including the rounding of the
    // fifth decimal place and the sign.
    assert_eq!(print_scaled(0), "0.0");
    assert_eq!(print_scaled(1), "0.00002");
    assert_eq!(print_scaled(PT / 2), "0.5");
    assert_eq!(print_scaled(-PT / 2), "-0.5");
    assert_eq!(print_scaled(10 * PT), "10.0");
}

#[test]
fn rule_success_a_page_break_ends_a_page() {
    let mut s = Scene::default();
    s.push(text(0, 0, &[u32::from(b'a')], 10));
    s.push(Op::PageBreak {
        width: PT,
        height: PT,
        span: SourceSpan::SYNTHETIC,
    });
    s.push(text(0, 0, &[u32::from(b'b')], 10));
    s.push(Op::PageBreak {
        width: PT,
        height: PT,
        span: SourceSpan::SYNTHETIC,
    });
    let svg = render(&s);
    assert_eq!(svg.matches("<svg ").count(), 2);
    assert_eq!(svg.matches("</svg>").count(), 2);
    assert!(svg.contains(r#"viewBox="0 0 0.996264 0.996264""#));
}

#[test]
fn rule_success_an_unterminated_scene_is_an_error() {
    let mut s = Scene::default();
    s.push(text(0, 0, &[u32::from(b'a')], 10));
    let mut out = String::new();
    assert_eq!(write(&s, &mut out), Err(Error::UnterminatedPage));
}

#[test]
fn rule_success_a_glyph_needs_a_character() {
    // 0x0C is the fi ligature in TeX text encoding: no character, so the
    // writer refuses rather than printing a form feed.
    assert_eq!(char_for(0x0C), None);
    assert_eq!(char_for(u32::from(b'A')), Some('A'));
    let s = scene(vec![], vec![text(0, 0, &[0x0C], 10)], PT, PT);
    let mut out = String::new();
    assert_eq!(
        write(&s, &mut out),
        Err(Error::NoUnicode {
            font: FontId(0),
            code: 0x0C,
        })
    );
}

// ----------------------------------------------------------------
// Outlines
// ----------------------------------------------------------------

/// A stand-in font: every glyph is a right triangle one point wide.
struct Triangle;

impl Glyphs for Triangle {
    fn outline(&self, _font: &Font, _code: u32) -> Option<Path> {
        Some(Path {
            segments: vec![
                Segment::MoveTo(0, 0),
                Segment::LineTo(PT, PT),
                Segment::Close,
            ],
            width: PT,
        })
    }
}

/// A font that has no outlines at all.
struct Blank;

impl Glyphs for Blank {
    fn outline(&self, _font: &Font, _code: u32) -> Option<Path> {
        None
    }
}

fn render_outlines(scene: &Scene, glyphs: &dyn Glyphs) -> String {
    let mut out = String::new();
    write_outlines(scene, glyphs, &mut out).expect("the scene writes");
    out
}

#[test]
fn rule_success_a_turned_run_is_drawn_under_a_matrix() {
    // dvips draws text under the current transformation, so a glyph in a
    // rotated picture is drawn rotated about the run's own origin.
    let s = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![turned(2 * PT, 3 * PT, [0.866025, 0.5, -0.5, 0.866025, 0.0, 0.0])],
        PT,
        4 * PT,
    );
    let svg = render_outlines(&s, &Triangle);
    assert!(
        svg.contains(r##"<g transform="matrix(0.866025 0.500000 -0.500000 0.866025 0.000000 0.000000)">"##),
        "{svg}"
    );
    assert!(svg.contains(r#"<use x="1.992528" y="2.988792""#), "{svg}");
    assert_eq!(svg.matches("</g>").count(), 1, "{svg}");
}

#[cfg(not(feature = "dvisvgm-paths"))]
#[test]
fn rule_success_an_outline_is_a_path_in_defs() {
    let s = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![text(2 * PT, 3 * PT, &[u32::from(b'A')], PT)],
        PT,
        4 * PT,
    );
    let svg = render_outlines(&s, &Triangle);
    // The glyph is a path in defs, and the page places it with use.
    assert!(
        svg.contains(r##"<path id="g0-65" d="M0.000000 0.000000L0.996264 -0.996264Z"/>"##),
        "{svg}"
    );
    assert!(
        svg.contains(r##"<use x="1.992528" y="2.988792" xlink:href="#g0-65"/>"##),
        "{svg}"
    );
    assert!(svg.contains(r#"xmlns:xlink="http://www.w3.org/1999/xlink""#));
}

#[test]
fn rule_success_a_glyph_is_defined_once() {
    // The same code twice in one run: one path, two uses.
    let s = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![text(0, PT, &[u32::from(b'A'), u32::from(b'A')], PT)],
        PT,
        2 * PT,
    );
    let svg = render_outlines(&s, &Triangle);
    assert_eq!(svg.matches("<path ").count(), 1, "{svg}");
    assert_eq!(svg.matches("<use ").count(), 2, "{svg}");
    // The second use is one advance further along.
    assert!(svg.contains(r#"<use x="0.996264" y="0.996264""#), "{svg}");
}

#[test]
fn rule_success_a_glyph_needs_an_outline() {
    let s = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![text(0, 0, &[u32::from(b'A')], PT)],
        PT,
        PT,
    );
    let mut out = String::new();
    assert_eq!(
        write_outlines(&s, &Blank, &mut out),
        Err(Error::NoOutline {
            font: FontId(0),
            code: u32::from(b'A'),
        })
    );
}

// ----------------------------------------------------------------
// APathIsDrawnAsAPathElement
// ----------------------------------------------------------------

/// A path op with the given paint.
fn path(paint: prelum_scene::Paint, colour: prelum_scene::Colour) -> Op {
    use prelum_scene::{Point, Segment as S};
    Op::Path {
        start: Point { x: 0, y: 0 },
        segments: vec![
            S::Line(Point { x: 10 * PT, y: 0 }),
            S::Line(Point { x: 10 * PT, y: 5 * PT }),
            S::Cubic {
                control1: Point { x: 8 * PT, y: 6 * PT },
                control2: Point { x: 2 * PT, y: 6 * PT },
                to: Point { x: 0, y: 5 * PT },
            },
            S::Close,
        ],
        paint,
        colour,
        width: PT / 8,
        dash: Vec::new(),
        join: 0,
        cap: 0,
        miter: 10.0,
        opacity: 1.0,
        shading: None,
        tiling: None,
        blend: None,
        mask: None,
        span: SourceSpan::SYNTHETIC,
    }
}

// The literal spellings below are the writer's own; with the
// `dvisvgm-paths` feature the same drawing is spelled with `H`/`V`/`S`,
// and these tests are not the place to pin that.
#[cfg(not(feature = "dvisvgm-paths"))]
#[test]
fn rule_success_a_path_is_drawn_as_a_path_element() {
    // A stroke keeps its colour, its width and its dash pattern; a fill uses
    // the fill attribute and no stroke at all.  The coordinates are the
    // scene's own, with y already pointing down.
    use prelum_scene::{Colour, Paint};
    let s = scene(vec![], vec![path(Paint::Stroke, Colour::Rgb(255, 0, 0))], PT, PT);
    let svg = render(&s);
    assert!(
        svg.contains(
            r##"<path d="M0.000000 0.000000L9.962640 0.000000L9.962640 4.981320C7.970112 5.977584 1.992528 5.977584 0.000000 4.981320Z" fill="none" stroke="#ff0000" stroke-width="0.124533" stroke-miterlimit="10"/>"##
        ),
        "{svg}"
    );

    let s = scene(vec![], vec![path(Paint::Fill, Colour::Gray(255))], PT, PT);
    let svg = render(&s);
    assert!(
        svg.contains(r##"fill="#ffffff"/>"##),
        "the fill has no stroke: {svg}"
    );
}

#[test]
fn rule_failure_a_path_is_drawn_as_a_path_element_1() {
    // The even-odd rule is written only when the scene asks for it.
    use prelum_scene::{Colour, Paint};
    let s = scene(vec![], vec![path(Paint::Fill, Colour::Gray(0))], PT, PT);
    assert!(!render(&s).contains("fill-rule"), "{s:?}");
    let s = scene(vec![], vec![path(Paint::Eofill, Colour::Gray(0))], PT, PT);
    assert!(render(&s).contains(r#"fill-rule="evenodd"/>"#), "{s:?}");
}

#[test]
fn rule_success_a_transparency_group_is_one_g_element() {
    // pgf places a transparency group as one object, so the writer emits
    // one `<g opacity>`: the paint inside is drawn opaque and the group is
    // composited once, which is what keeps two crossing strokes from
    // darkening where they cross.
    use prelum_scene::{Colour, Paint};
    let s = scene(
        vec![],
        vec![
            Op::Group {
                opacity: 0.5,
                matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                span: SourceSpan::SYNTHETIC,
            },
            path(Paint::Stroke, Colour::Gray(0)),
            Op::EndGroup {
                span: SourceSpan::SYNTHETIC,
            },
        ],
        PT,
        PT,
    );
    let svg = render(&s);
    assert!(svg.contains("<g opacity=\"0.5000\""), "{svg}");
    assert_eq!(svg.matches("</g>").count(), 1, "{svg}");
}

#[test]
fn text_mode_keeps_an_image_and_its_xlink_namespace() {
    let data: Arc<[u8]> = Arc::from(vec![137u8, 80, 78, 71]);
    let s = scene(
        vec![],
        vec![Op::Image {
            origin: prelum_scene::Point { x: 0, y: 0 },
            u: prelum_scene::Point { x: 10 * PT, y: 0 },
            v: prelum_scene::Point { x: 0, y: 10 * PT },
            data,
            mime: "image/png",
            interpolate: false,
            span: SourceSpan::SYNTHETIC,
        }],
        10 * PT,
        10 * PT,
    );
    let svg = render(&s);
    assert!(svg.contains(r#"xmlns:xlink="http://www.w3.org/1999/xlink""#), "{svg}");
    assert!(svg.contains("<image "), "{svg}");
    assert!(svg.contains("data:image/png;base64,"), "{svg}");
}
