//! Per-document font subset caching and deterministic SVG output.

use prelum_scene::{
    Colour, Font, FontId, Op, Paint, PlacedGlyph, Point, Scene, Segment, Shading, SourceSpan,
    TileShape, Tiling,
};
use prelum_type1::Library;

const PT: i32 = 65_536;

fn encrypt(plain: &[u8], key: u16) -> Vec<u8> {
    let mut r = key;
    plain
        .iter()
        .map(|&p| {
            let c = p ^ (r >> 8) as u8;
            r = u16::from(c)
                .wrapping_add(r)
                .wrapping_mul(52_845)
                .wrapping_add(22_719);
            c
        })
        .collect()
}

fn segment(out: &mut Vec<u8>, kind: u8, body: &[u8]) {
    out.push(0x80);
    out.push(kind);
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
    out.extend_from_slice(body);
}

fn blob(program: &[u8]) -> Vec<u8> {
    let mut plain = vec![0, 0, 0, 0];
    plain.extend_from_slice(program);
    encrypt(&plain, 4_330)
}

struct Cs(Vec<u8>);

impl Cs {
    fn new() -> Cs {
        Cs(Vec::new())
    }

    fn n(&mut self, value: i32) -> &mut Cs {
        match value {
            -107..=107 => self.0.push(u8::try_from(value + 139).unwrap()),
            108..=1_131 => {
                let v = value - 108;
                self.0.push(u8::try_from(247 + v / 256).unwrap());
                self.0.push(u8::try_from(v % 256).unwrap());
            }
            -1_131..=-108 => {
                let v = -value - 108;
                self.0.push(u8::try_from(251 + v / 256).unwrap());
                self.0.push(u8::try_from(v % 256).unwrap());
            }
            other => {
                self.0.push(255);
                self.0.extend_from_slice(&other.to_be_bytes());
            }
        }
        self
    }

    fn op(&mut self, op: u8) -> &mut Cs {
        self.0.push(op);
        self
    }

    fn bytes(&self) -> Vec<u8> {
        self.0.clone()
    }
}

fn glyph(width: i32) -> Vec<u8> {
    Cs::new()
        .n(0)
        .n(width)
        .op(13)
        .n(0)
        .n(0)
        .op(21)
        .n(300)
        .n(0)
        .op(5)
        .n(0)
        .n(500)
        .op(5)
        .op(14)
        .bytes()
}

fn program() -> Vec<u8> {
    let clear = concat!(
        "%!PS-AdobeFont-1.0: test\n",
        "/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n",
        "/Encoding 256 array\n",
        "0 1 255 {1 index exch /.notdef put} for\n",
        "dup 65 /A put\n",
        "dup 66 /B put\n",
        "readonly def\n",
        "currentfile eexec\n",
    );
    let mut plain: Vec<u8> = Vec::new();
    plain.extend_from_slice(b"dup/Private 8 dict dup begin\n");
    plain.extend_from_slice(b"/RD{string currentfile exch readstring pop}def\n");
    plain.extend_from_slice(b"/Subrs 0 array\n");
    plain.extend_from_slice(b"/CharStrings 2 dict dup begin\n");
    for (name, width) in [(b"A", 600), (b"B", 600)] {
        let body = blob(&glyph(width));
        plain.extend_from_slice(b"/");
        plain.extend_from_slice(name);
        plain.extend_from_slice(format!(" {} RD ", body.len()).as_bytes());
        plain.extend_from_slice(&body);
        plain.extend_from_slice(b" ND\n");
    }
    plain.extend_from_slice(b"end end\n");
    let mut encrypted = vec![0u8; 4];
    encrypted.extend_from_slice(&plain);
    let encrypted = encrypt(&encrypted, 55_665);
    let mut out = Vec::new();
    segment(&mut out, 1, clear.as_bytes());
    segment(&mut out, 2, &encrypted);
    segment(&mut out, 3, b"");
    out
}

fn library() -> Library {
    let mut library = Library::new();
    library
        .insert(b"test", &program())
        .expect("the synthetic font parses");
    library
}

fn text(x: i32, y: i32, codes: &[u32]) -> Op {
    Op::Text {
        x,
        y,
        font: FontId(0),
        width: i32::try_from(codes.len()).unwrap() * 600 * PT / 1000,
        glyphs: codes
            .iter()
            .map(|&code| PlacedGlyph {
                code,
                advance: 600 * PT / 1000,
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

fn page(scene: &mut Scene, codes: &[u32]) {
    scene.push(text(PT, 2 * PT, codes));
    scene.push(Op::PageBreak {
        width: 4 * PT,
        height: 4 * PT,
        span: SourceSpan::SYNTHETIC,
    });
}

fn scene(pages: &[&[u32]]) -> Scene {
    let mut scene = Scene::default();
    scene.add_font(Font {
        name: b"test".to_vec().into_boxed_slice(),
        size: 10 * PT,
        shift: 0,
    });
    for codes in pages {
        page(&mut scene, codes);
    }
    scene
}

fn faces(svg: &str) -> Vec<&str> {
    svg.lines()
        .filter(|line| line.contains("@font-face"))
        .collect()
}

#[test]
fn identical_font_sets_share_one_face_across_pages() {
    let scene = scene(&[&[65, 66], &[66, 65], &[65, 66, 66]]);
    let library = library();
    let mut svg = String::new();
    let warnings = prelum_svg::write_embedded(&scene, &library, &mut svg).expect("writes");
    assert!(warnings.is_empty(), "{warnings:?}");
    let face_lines = faces(&svg);
    assert_eq!(face_lines.len(), 3, "{svg}");
    assert_eq!(face_lines[0], face_lines[1]);
    assert_eq!(face_lines[0], face_lines[2]);
}

#[test]
fn different_font_sets_get_different_faces() {
    let scene = scene(&[&[65], &[65, 66]]);
    let library = library();
    let mut svg = String::new();
    prelum_svg::write_embedded(&scene, &library, &mut svg).expect("writes");
    let face_lines = faces(&svg);
    assert_eq!(face_lines.len(), 2, "{svg}");
    assert_ne!(face_lines[0], face_lines[1]);
}

fn render_embedded(
    scene: &Scene,
    library: &Library,
    out: &mut String,
) -> Result<(), prelum_svg::Error> {
    prelum_svg::write_embedded(scene, library, out).map(|_| ())
}

fn render_outlines(
    scene: &Scene,
    library: &Library,
    out: &mut String,
) -> Result<(), prelum_svg::Error> {
    prelum_svg::write_outlines(scene, library, out)
}

fn render_text(
    scene: &Scene,
    _library: &Library,
    out: &mut String,
) -> Result<(), prelum_svg::Error> {
    prelum_svg::write(scene, out)
}

fn shaded_path() -> Op {
    Op::Path {
        start: Point { x: 0, y: 0 },
        segments: vec![
            Segment::Line(Point { x: PT, y: 0 }),
            Segment::Line(Point { x: PT, y: PT }),
            Segment::Close,
        ],
        paint: Paint::Fill,
        colour: Colour::Gray(0),
        width: 0,
        dash: Vec::new(),
        join: 0,
        cap: 0,
        miter: 10.0,
        opacity: 1.0,
        shading: Some(Box::new(Shading::Linear {
            from: Point { x: 0, y: 0 },
            to: Point { x: PT, y: 0 },
            stops: vec![(0.0, Colour::Gray(0)), (1.0, Colour::Gray(255))],
        })),
        tiling: None,
        blend: None,
        mask: None,
        span: SourceSpan::SYNTHETIC,
    }
}

fn tiled_path() -> Op {
    Op::Path {
        start: Point { x: 0, y: 0 },
        segments: vec![
            Segment::Line(Point { x: PT, y: 0 }),
            Segment::Line(Point { x: PT, y: PT }),
            Segment::Close,
        ],
        paint: Paint::Fill,
        colour: Colour::Gray(0),
        width: 0,
        dash: Vec::new(),
        join: 0,
        cap: 0,
        miter: 10.0,
        opacity: 1.0,
        shading: None,
        tiling: Some(Box::new(Tiling {
            bbox: [Point { x: 0, y: 0 }, Point { x: PT, y: PT }],
            matrix: [1.0, 0.0, 0.0, -1.0, 0.0, PT as f64],
            xstep: PT,
            ystep: PT,
            pdf_space: false,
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
        })),
        blend: None,
        mask: None,
        span: SourceSpan::SYNTHETIC,
    }
}

#[test]
fn every_mode_renders_the_same_bytes_twice() {
    let mut scene = scene(&[&[65, 66], &[66, 65]]);
    scene.push(shaded_path());
    scene.push(tiled_path());
    scene.push(Op::PageBreak {
        width: 4 * PT,
        height: 4 * PT,
        span: SourceSpan::SYNTHETIC,
    });
    let library = library();
    type Render = fn(&Scene, &Library, &mut String) -> Result<(), prelum_svg::Error>;
    let renderers: [Render; 3] = [render_embedded, render_outlines, render_text];
    for render in renderers {
        let mut first = String::new();
        render(&scene, &library, &mut first).expect("first render writes");
        let mut second = String::new();
        render(&scene, &library, &mut second).expect("second render writes");
        assert_eq!(first, second);
        assert!(!first.is_empty());
        assert!(first.contains("id=\"shade1\""), "{first}");
        assert!(first.contains("id=\"tile1\""), "{first}");
    }
}
