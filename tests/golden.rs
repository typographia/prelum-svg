//! Golden SVG bytes for shading, tiling, masks, turned rules and text.
//!
//! The digest was captured before `prelum-scene::Op` started boxing its large
//! optional payloads; boxing must not change a single output byte.

use prelum_scene::{
    Colour, Digest, Font, FontId, MaskShape, Op, Paint, PlacedGlyph, Point, Scene, Segment,
    Shading, SourceSpan, TileShape, Tiling,
};

const PT: i32 = 65_536;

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

fn font(name: &[u8], size: i32) -> Font {
    Font {
        name: name.to_vec().into_boxed_slice(),
        size,
        shift: 0,
    }
}

fn path(paint: Paint, colour: Colour) -> Op {
    Op::Path {
        start: Point { x: 0, y: 0 },
        segments: vec![
            Segment::Line(Point { x: 10 * PT, y: 0 }),
            Segment::Line(Point { x: 10 * PT, y: 5 * PT }),
            Segment::Cubic {
                control1: Point { x: 8 * PT, y: 6 * PT },
                control2: Point { x: 2 * PT, y: 6 * PT },
                to: Point { x: 0, y: 5 * PT },
            },
            Segment::Close,
        ],
        paint,
        colour,
        width: PT / 8,
        dash: vec![PT, 2 * PT],
        join: 1,
        cap: 2,
        miter: 10.0,
        opacity: 0.5,
        shading: None,
        tiling: None,
        blend: Some("Multiply".to_string()),
        mask: None,
        span: SourceSpan::SYNTHETIC,
    }
}

fn shaded_path() -> Op {
    let mut op = path(Paint::Fill, Colour::Gray(0));
    if let Op::Path { shading, .. } = &mut op {
        *shading = Some(Box::new(Shading::Radial {
            from: Point { x: 0, y: 0 },
            from_radius: 0,
            to: Point { x: 5 * PT, y: 5 * PT },
            to_radius: 5 * PT,
            affine: Some(Box::new([2.0, 0.0, 0.0, 2.0, 0.0, 0.0])),
            stops: vec![
                (0.0, Colour::Gray(0)),
                (0.5, Colour::Gray(128)),
                (1.0, Colour::Gray(255)),
            ],
        }));
    }
    op
}

fn tiled_path() -> Op {
    let mut op = path(Paint::Fill, Colour::Gray(0));
    if let Op::Path { tiling, .. } = &mut op {
        *tiling = Some(Box::new(Tiling {
            bbox: [Point { x: 0, y: 0 }, Point { x: PT, y: PT }],
            matrix: [1.0, 0.0, 0.0, -1.0, 0.0, PT as f64],
            xstep: PT,
            ystep: PT,
            pdf_space: true,
            tile: vec![TileShape {
                start: Point { x: 0, y: 0 },
                segments: vec![Segment::Line(Point { x: PT, y: 0 })],
                paint: Paint::Stroke,
                colour: Colour::Gray(0),
                width: 0,
                join: 0,
                miter: 10.0,
                opacity: 1.0,
            }],
        }));
    }
    op
}

fn mask() -> Op {
    Op::Mask {
        id: 9,
        shapes: vec![MaskShape {
            start: Point { x: 0, y: 0 },
            segments: vec![
                Segment::Move(Point { x: 0, y: 0 }),
                Segment::Line(Point { x: 2 * PT, y: 0 }),
                Segment::Close,
            ],
            paint: Paint::Fill,
            colour: Colour::Gray(255),
            width: 0,
            join: 0,
            miter: 10.0,
            shading: Some(Box::new(Shading::Linear {
                from: Point { x: 0, y: 0 },
                to: Point { x: 2 * PT, y: 0 },
                stops: vec![(0.0, Colour::Gray(0)), (1.0, Colour::Gray(255))],
            })),
        }],
        ops: vec![Op::Rect {
            x: 0,
            y: 0,
            width: PT,
            height: PT,
            colour: Colour::Gray(0),
            turn: None,
            opacity: 1.0,
            span: SourceSpan::SYNTHETIC,
        }],
        matrix: [1.0, 0.0, 0.0, 1.0, 1.0, 2.0],
        span: SourceSpan::SYNTHETIC,
    }
}

fn text() -> Op {
    Op::Text {
        x: PT,
        y: 2 * PT,
        font: FontId(0),
        width: 5 * PT,
        glyphs: vec![PlacedGlyph {
            code: u32::from(b'A'),
            advance: 5 * PT,
            ..PlacedGlyph::default()
        }],
        text: None,
        matrix: Some(Box::new([0.866025, 0.5, -0.5, 0.866025, 0.0, 0.0])),
        colour: Colour::Gray(0),
        opacity: 1.0,
        span: SourceSpan::SYNTHETIC,
    }
}

struct Triangle;

impl prelum_svg::Glyphs for Triangle {
    fn outline(&self, _font: &Font, _code: u32) -> Option<prelum_type1::Path> {
        Some(prelum_type1::Path {
            segments: vec![
                prelum_type1::Segment::MoveTo(0, 0),
                prelum_type1::Segment::LineTo(PT, PT),
                prelum_type1::Segment::Close,
            ],
            width: PT,
        })
    }
}

#[cfg(not(feature = "dvisvgm-paths"))]
#[test]
fn rich_scene_svg_and_outline_bytes_are_golden() {
    let scene = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![
            Op::Rect {
                x: 0,
                y: PT,
                width: 10 * PT,
                height: PT / 2,
                colour: Colour::Gray(0),
                turn: Some(Box::new([1.0, 0.0, 0.0, 1.0, 2.0, 3.0])),
                opacity: 0.5,
                span: SourceSpan::SYNTHETIC,
            },
            text(),
            path(Paint::Stroke, Colour::Rgb(255, 0, 0)),
            shaded_path(),
            tiled_path(),
            mask(),
            Op::Group {
                opacity: 0.5,
                matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                span: SourceSpan::SYNTHETIC,
            },
            path(Paint::Fill, Colour::Gray(10)),
            Op::EndGroup {
                span: SourceSpan::SYNTHETIC,
            },
        ],
        PT,
        PT,
    );

    let mut svg = String::new();
    prelum_svg::write(&scene, &mut svg).expect("the rich scene writes");
    assert_eq!(svg.len(), 3719, "SVG length changed");
    assert_eq!(
        Digest::of(svg.as_bytes()).to_hex(),
        "efae38bca78128d56332732e53dffcd423ca4af3eed3537ce816b19eaf34a764",
        "SVG bytes changed after boxing"
    );
    let mut again = String::new();
    prelum_svg::write(&scene, &mut again).expect("the rich scene writes again");
    assert_eq!(svg, again, "SVG output is deterministic");

    let mut outlines = String::new();
    prelum_svg::write_outlines(&scene, &Triangle, &mut outlines)
        .expect("the rich scene writes as outlines");
    assert_eq!(outlines.len(), 3818, "outline SVG length changed");
    assert_eq!(
        Digest::of(outlines.as_bytes()).to_hex(),
        "3a2c4c52bf5b616f7e4039f5beb7d73c232269c44d393fc70b47070df2671a5e",
        "outline SVG bytes changed after boxing"
    );
}
