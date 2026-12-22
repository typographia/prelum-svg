//! OpenType embedding through the generic `FontPrograms` source.
//!
//! The old embedded writer only knew Type 1 programs.  An OpenType program is
//! embedded whole as `format("opentype")`, shaped runs stay text, and runs
//! without characters fall back to the same outline paths the outlines mode
//! writes.

use std::path::PathBuf;

use prelum_scene::{
    CodeSpace, Colour, Font, FontId, Op, PlacedGlyph, Scene, SourceSpan,
};
use prelum_svg::{write_embedded_fonts, Error, Face, FontPrograms, Glyphs, Warning};
use prelum_type1::Path;

const PT: i32 = 65_536;

fn refs_font() -> Option<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../refs/engines/tectonic/tests/assets/lmroman12-regular.otf");
    std::fs::read(path).ok()
}

struct RealOtf {
    name: &'static [u8],
    bytes: Vec<u8>,
    font: prelum_font_otf::Font,
    restricted: bool,
    character: Option<char>,
}

impl RealOtf {
    fn new(name: &'static [u8], bytes: Vec<u8>) -> Self {
        let font = prelum_font_otf::Font::parse(&bytes).expect("the reference font parses");
        RealOtf {
            name,
            bytes,
            font,
            restricted: false,
            character: None,
        }
    }

    fn restricted(mut self) -> Self {
        self.restricted = true;
        self
    }

    fn character(mut self, ch: char) -> Self {
        self.character = Some(ch);
        self
    }
}

impl Glyphs for RealOtf {
    fn outline(&self, font: &Font, code: u32) -> Option<Path> {
        if font.name.as_ref() != self.name {
            return None;
        }
        self.font
            .outline(u16::try_from(code).ok()?, font.size)
            .ok()
            .flatten()
    }
}

impl FontPrograms for RealOtf {
    fn program(&self, font: &Font) -> Option<&[u8]> {
        (font.name.as_ref() == self.name).then_some(self.bytes.as_slice())
    }

    fn allows(&self, font: &Font) -> bool {
        font.name.as_ref() == self.name && !self.restricted
    }

    fn character(&self, font: &Font, _code: u32) -> Option<char> {
        if font.name.as_ref() == self.name {
            self.character
        } else {
            None
        }
    }

    fn face(
        &self,
        font: &Font,
        _id: FontId,
        _space: CodeSpace,
        _codes: &[u32],
    ) -> Result<Option<Face>, Error> {
        if font.name.as_ref() != self.name {
            return Ok(None);
        }
        Ok(Some(Face {
            mime: "font/otf",
            format: "opentype",
            data: self.bytes.clone(),
        }))
    }
}

fn scene(name: &'static [u8], space: CodeSpace, op: Op) -> Scene {
    let mut scene = Scene::default();
    scene.add_font_in(
        Font {
            name: name.to_vec().into_boxed_slice(),
            size: 10 * PT,
            shift: 0,
        },
        space,
    );
    scene.push(op);
    scene.push(Op::PageBreak {
        width: 100 * PT,
        height: 100 * PT,
        span: SourceSpan::SYNTHETIC,
    });
    scene
}

fn text_op(codes: &[u32], text: Option<&[u32]>) -> Op {
    Op::Text {
        x: PT,
        y: 2 * PT,
        font: FontId(0),
        width: 10 * PT,
        glyphs: codes
            .iter()
            .map(|&code| PlacedGlyph {
                code,
                advance: 5 * PT,
                ..PlacedGlyph::default()
            })
            .collect(),
        text: text.map(<[u32]>::to_vec),
        matrix: None,
        colour: Colour::Gray(0),
        opacity: 1.0,
        span: SourceSpan::SYNTHETIC,
    }
}

fn decode_base64(text: &str) -> Vec<u8> {
    fn value(byte: u8) -> u32 {
        match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => 0,
        }
    }
    let mut out = Vec::new();
    for chunk in text.as_bytes().chunks(4) {
        let padding = chunk.iter().filter(|&&byte| byte == b'=').count();
        let mut word = 0u32;
        for &byte in chunk {
            word = (word << 6) | value(byte);
        }
        out.push((word >> 16) as u8);
        if chunk.len() - padding > 2 {
            out.push((word >> 8) as u8);
        }
        if chunk.len() - padding > 3 {
            out.push(word as u8);
        }
    }
    out
}

fn embedded_font(svg: &str, mime: &str, format: &str) -> (String, Vec<u8>) {
    let marker = format!("src:url(data:{mime};base64,");
    let start = svg.find(&marker).expect("a data URI") + marker.len();
    let end_marker = format!(") format(\"{format}\")");
    let end = svg[start..]
        .find(&end_marker)
        .expect("the CSS format")
        + start;
    (svg[start..end].to_string(), decode_base64(&svg[start..end]))
}

#[test]
fn a_shaped_opentype_run_is_text_with_the_whole_face_embedded() {
    let Some(bytes) = refs_font() else {
        return;
    };
    let font = RealOtf::new(b"lmroman12-regular.otf", bytes.clone());
    let glyph_h = font.font.glyph_id_for_char('H').expect("H is mapped");
    let glyph_i = font.font.glyph_id_for_char('i').expect("i is mapped");
    let scene = scene(
        b"lmroman12-regular.otf",
        CodeSpace::GlyphId,
        text_op(
            &[u32::from(glyph_h), u32::from(glyph_i)],
            Some(&[u32::from('H'), u32::from('i')]),
        ),
    );

    let mut svg = String::new();
    let warnings = write_embedded_fonts(&scene, &font, &mut svg).expect("the document writes");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(svg.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
    assert!(svg.contains(">Hi</text>"), "{svg}");
    assert!(
        svg.contains(
            "@font-face{font-family:\"lmroman12-regular.otf\";src:url(data:font/otf;base64,"
        ),
        "{svg}"
    );
    assert!(svg.contains("format(\"opentype\")"), "{svg}");
    assert!(!svg.contains("<path "), "the shaped run is text: {svg}");
    let (_, embedded) = embedded_font(&svg, "font/otf", "opentype");
    assert_eq!(embedded, bytes, "the face embeds the whole program");

    let mut again = String::new();
    write_embedded_fonts(&scene, &font, &mut again).expect("the document writes again");
    assert_eq!(svg, again, "two writes are byte-identical");
}

#[test]
fn an_unshaped_opentype_run_uses_the_source_character() {
    let Some(bytes) = refs_font() else {
        return;
    };
    let font = RealOtf::new(b"lmroman12-regular.otf", bytes).character('A');
    let glyph_a = font.font.glyph_id_for_char('A').expect("A is mapped");
    let scene = scene(
        b"lmroman12-regular.otf",
        CodeSpace::Tex,
        text_op(&[u32::from(glyph_a)], None),
    );

    let mut svg = String::new();
    write_embedded_fonts(&scene, &font, &mut svg).expect("the document writes");
    assert!(svg.contains(">A</text>"), "{svg}");
    assert!(svg.contains("format(\"opentype\")"), "{svg}");
    assert!(!svg.contains("<use "), "{svg}");
}

#[test]
fn a_glyph_id_without_a_character_falls_back_to_an_outline() {
    let Some(bytes) = refs_font() else {
        return;
    };
    let font = RealOtf::new(b"lmroman12-regular.otf", bytes);
    let glyph_a = font.font.glyph_id_for_char('A').expect("A is mapped");
    let scene = scene(
        b"lmroman12-regular.otf",
        CodeSpace::GlyphId,
        text_op(&[u32::from(glyph_a)], None),
    );

    let mut svg = String::new();
    let warnings = write_embedded_fonts(&scene, &font, &mut svg).expect("the document writes");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(svg.contains("format(\"opentype\")"), "the face is embedded: {svg}");
    assert!(!svg.contains("<text "), "the glyph is drawn: {svg}");
    assert!(
        svg.contains(&format!("<path id=\"g0-{}\"", u32::from(glyph_a))),
        "{svg}"
    );
    assert!(
        svg.contains(&format!("xlink:href=\"#g0-{}\"", u32::from(glyph_a))),
        "{svg}"
    );
}

#[test]
fn a_restricted_opentype_font_is_drawn_and_warned_about() {
    let Some(bytes) = refs_font() else {
        return;
    };
    let font = RealOtf::new(b"lmroman12-regular.otf", bytes).restricted();
    let glyph_a = font.font.glyph_id_for_char('A').expect("A is mapped");
    let scene = scene(
        b"lmroman12-regular.otf",
        CodeSpace::GlyphId,
        text_op(
            &[u32::from(glyph_a)],
            Some(&[u32::from('A')]),
        ),
    );

    let mut svg = String::new();
    let warnings = write_embedded_fonts(&scene, &font, &mut svg).expect("the document writes");
    assert_eq!(
        warnings,
        vec![Warning::RestrictedFont {
            font: b"lmroman12-regular.otf".to_vec()
        }]
    );
    assert!(!svg.contains("@font-face"), "{svg}");
    assert!(!svg.contains("<text "), "{svg}");
    assert!(
        svg.contains(&format!("<path id=\"g0-{}\"", u32::from(glyph_a))),
        "{svg}"
    );
}

#[test]
fn a_missing_program_draws_outlines_without_a_warning() {
    let Some(bytes) = refs_font() else {
        return;
    };
    let parsed = prelum_font_otf::Font::parse(&bytes).expect("the reference font parses");
    let glyph_a = parsed.glyph_id_for_char('A').expect("A is mapped");
    let scene = scene(
        b"missing.otf",
        CodeSpace::GlyphId,
        text_op(&[u32::from(glyph_a)], None),
    );
    struct Missing {
        font: prelum_font_otf::Font,
    }
    impl Glyphs for Missing {
        fn outline(&self, font: &Font, code: u32) -> Option<Path> {
            self.font
                .outline(u16::try_from(code).ok()?, font.size)
                .ok()
                .flatten()
        }
    }
    impl FontPrograms for Missing {
        fn program(&self, _font: &Font) -> Option<&[u8]> {
            None
        }
        fn character(&self, _font: &Font, _code: u32) -> Option<char> {
            None
        }
        fn face(
            &self,
            _font: &Font,
            _id: FontId,
            _space: CodeSpace,
            _codes: &[u32],
        ) -> Result<Option<Face>, Error> {
            Ok(None)
        }
    }
    let missing = Missing { font: parsed };
    let mut svg = String::new();
    let warnings =
        write_embedded_fonts(&scene, &missing, &mut svg).expect("the document writes");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(!svg.contains("@font-face"), "{svg}");
    assert!(!svg.contains("<text "), "{svg}");
    assert!(svg.contains("<use "), "{svg}");
}
