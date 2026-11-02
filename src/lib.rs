//! Scene to SVG.
//!
//! The writer is a dumb serialiser: no layout, no measurement, no font access
//! (`docs/07-spec.md` 8.2).  Every coordinate it prints was resolved by the
//! layout, and every number is the one `print_scaled` gives, so the SVG agrees
//! with the transcript digit for digit.
//!
//! Two text modes, both over the same scene.  [`write`] is the default: a run
//! becomes one `<text>` element carrying the string, the baseline and the font,
//! which is selectable and accessible.  [`write_outlines`] turns each glyph into
//! a path in `<defs>` and places it with `<use>`, which needs no font on the
//! viewer's machine; it is what a print workflow wants and what a font without
//! a character for a code requires.

use core::fmt::{self, Write};

use prelum_box::print_scaled;
use prelum_scene::{Font, FontId, Op, PageSize, Scene};
use prelum_type1::{Library, Path, Segment};

/// The outlines a scene's glyphs need.
///
/// The scene carries codes, not shapes, so the writer asks for the shape when
/// it is writing outlines.  That is the one place a writer touches a font, and
/// it touches it for geometry, never for metrics.
pub trait Glyphs {
    /// The outline of a glyph, in scaled points at the font's size.
    fn outline(&self, font: &Font, code: u32) -> Option<Path>;
}

impl Glyphs for Library {
    fn outline(&self, font: &Font, code: u32) -> Option<Path> {
        Library::outline(self, &font.name, code, font.size)
            .ok()
            .flatten()
    }
}

/// Why a scene could not be written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The scene has ops after its last page break, so the last page has no
    /// size.  A scene built by `Scene::push_page` never does this.
    UnterminatedPage,
    /// A glyph's code has no character in the output encoding.  Text mode
    /// writes characters, so it cannot write a ligature glyph; the outlines
    /// mode can.
    NoUnicode {
        /// The font the glyph is set in.
        font: FontId,
        /// The code that has no character.
        code: u32,
    },
    /// A glyph's code has no outline, or the font program is not there.
    NoOutline {
        /// The font the glyph is set in.
        font: FontId,
        /// The code that has no outline.
        code: u32,
    },
    /// The output sink failed.
    Format,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnterminatedPage => f.write_str("the scene ends without a page break"),
            Error::NoUnicode { font, code } => {
                write!(f, "glyph {code} of font {} has no character", font.0)
            }
            Error::NoOutline { font, code } => {
                write!(f, "glyph {code} of font {} has no outline", font.0)
            }
            Error::Format => f.write_str("the output sink failed"),
        }
    }
}

impl std::error::Error for Error {}

/// Write a scene as text: one `<text>` element per run.
///
/// # Errors
///
/// Fails when the scene is unterminated, when a glyph has no character in the
/// output encoding, or when the sink fails.
pub fn write(scene: &Scene, out: &mut dyn Write) -> Result<(), Error> {
    write_document(scene, None, out)
}

/// Write a scene as outlines: one `<path>` per glyph in `<defs>`, placed by
/// `<use>`.
///
/// # Errors
///
/// Fails when the scene is unterminated, when a glyph has no outline, or when
/// the sink fails.
pub fn write_outlines(
    scene: &Scene,
    glyphs: &dyn Glyphs,
    out: &mut dyn Write,
) -> Result<(), Error> {
    write_document(scene, Some(glyphs), out)
}

fn write_document(
    scene: &Scene,
    glyphs: Option<&dyn Glyphs>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    put(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")?;
    for page in scene.pages() {
        let size = page.size.ok_or(Error::UnterminatedPage)?;
        write_page(scene, size, page.ops, glyphs, out)?;
    }
    Ok(())
}

/// One page: the header, the ops, and the closing tag.
fn write_page(
    scene: &Scene,
    size: PageSize,
    ops: &[Op],
    glyphs: Option<&dyn Glyphs>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let width = print_scaled(size.width);
    let height = print_scaled(size.height);
    let xlink = if glyphs.is_some() {
        " xmlns:xlink=\"http://www.w3.org/1999/xlink\""
    } else {
        ""
    };
    put(
        out,
        &format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"{xlink} version=\"1.1\" width=\"{width}pt\" height=\"{height}pt\" viewBox=\"0 0 {width} {height}\">\n"
        ),
    )?;
    if let Some(glyphs) = glyphs {
        write_defs(scene, ops, glyphs, out)?;
    }
    for op in ops {
        match glyphs {
            Some(glyphs) => write_outline_op(scene, op, glyphs, out)?,
            None => write_text_op(scene, op, out)?,
        }
    }
    put(out, "</svg>\n")
}

/// A `<rect>` for a rule; a `<text>` for a run.
fn write_text_op(scene: &Scene, op: &Op, out: &mut dyn Write) -> Result<(), Error> {
    match op {
        Op::Rect {
            x,
            y,
            width,
            height,
            ..
        } => {
            let line = format!(
                "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#000000\"/>\n",
                print_scaled(*x),
                print_scaled(*y),
                print_scaled(*width),
                print_scaled(*height),
            );
            put(out, &line)
        }
        Op::Text {
            x, y, font, glyphs, ..
        } => {
            let mut text = String::with_capacity(glyphs.len());
            for glyph in glyphs {
                let ch = char_for(glyph.code).ok_or(Error::NoUnicode {
                    font: *font,
                    code: glyph.code,
                })?;
                push_escaped(&mut text, ch);
            }
            let known = scene.font(*font);
            let name = known.map(|f| escape(&String::from_utf8_lossy(&f.name)));
            let size = known.map_or(0, |f| f.size);
            let line = format!(
                "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{text}</text>\n",
                print_scaled(*x),
                print_scaled(*y),
                name.unwrap_or_default(),
                print_scaled(size),
            );
            put(out, &line)
        }
        Op::PageBreak { .. } => Ok(()),
    }
}

/// The same page as outlines: `<use>` per glyph.
fn write_outline_op(
    scene: &Scene,
    op: &Op,
    glyphs: &dyn Glyphs,
    out: &mut dyn Write,
) -> Result<(), Error> {
    match op {
        Op::Text {
            x,
            y,
            font,
            glyphs: run,
            ..
        } => {
            let Some(known) = scene.font(*font) else {
                return Err(Error::NoOutline {
                    font: *font,
                    code: run.first().map_or(0, |g| g.code),
                });
            };
            let mut at = *x;
            for glyph in run {
                if glyphs.outline(known, glyph.code).is_none() {
                    return Err(Error::NoOutline {
                        font: *font,
                        code: glyph.code,
                    });
                }
                let line = format!(
                    "  <use x=\"{}\" y=\"{}\" xlink:href=\"#{}\"/>\n",
                    print_scaled(at),
                    print_scaled(*y),
                    glyph_id(*font, glyph.code),
                );
                put(out, &line)?;
                at = at.saturating_add(glyph.advance);
            }
            Ok(())
        }
        Op::Rect { .. } => write_text_op(scene, op, out),
        Op::PageBreak { .. } => Ok(()),
    }
}

/// The glyphs this page uses, each defined once.
fn write_defs(
    scene: &Scene,
    ops: &[Op],
    glyphs: &dyn Glyphs,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let mut defined: Vec<(FontId, u32)> = Vec::new();
    put(out, "  <defs>\n")?;
    for op in ops {
        let Op::Text {
            font, glyphs: run, ..
        } = op
        else {
            continue;
        };
        let Some(known) = scene.font(*font) else {
            continue;
        };
        for glyph in run {
            if defined.contains(&(*font, glyph.code)) {
                continue;
            }
            defined.push((*font, glyph.code));
            let path = glyphs.outline(known, glyph.code).ok_or(Error::NoOutline {
                font: *font,
                code: glyph.code,
            })?;
            let line = format!(
                "    <path id=\"{}\" d=\"{}\"/>\n",
                glyph_id(*font, glyph.code),
                path_data(&path),
            );
            put(out, &line)?;
        }
    }
    put(out, "  </defs>\n")
}

/// A path as SVG data, with y negated: font units grow up, SVG grows down.
fn path_data(path: &Path) -> String {
    let mut data = String::new();
    for segment in &path.segments {
        match segment {
            Segment::MoveTo(x, y) => {
                data.push_str(&format!("M{} {}", print_scaled(*x), down(*y)));
            }
            Segment::LineTo(x, y) => {
                data.push_str(&format!("L{} {}", print_scaled(*x), down(*y)));
            }
            Segment::CurveTo(a, b, c, d, e, f) => {
                data.push_str(&format!(
                    "C{} {} {} {} {} {}",
                    print_scaled(*a),
                    down(*b),
                    print_scaled(*c),
                    down(*d),
                    print_scaled(*e),
                    down(*f),
                ));
            }
            Segment::Close => data.push('Z'),
        }
    }
    data
}

/// A vertical coordinate in the SVG system.
fn down(y: i32) -> String {
    print_scaled(y.saturating_neg())
}

fn glyph_id(font: FontId, code: u32) -> String {
    format!("g{}-{code}", font.0)
}

/// The character a font code stands for in the output encoding.
///
/// TeX's text encoding puts printable ASCII in 0x20..=0x7A; 0x7B..=0x7F are
/// the dashes and quotes of OT1, and 0x0B..=0x0F are the ligatures, neither of
/// which is ASCII.  A font with a different coding scheme needs a real table,
/// which arrives with the font-loading slice.
#[must_use]
pub fn char_for(code: u32) -> Option<char> {
    if (0x20..=0x7A).contains(&code) {
        char::from_u32(code)
    } else {
        None
    }
}

/// Write a string, mapping a sink failure.
fn put(out: &mut dyn Write, s: &str) -> Result<(), Error> {
    out.write_str(s).map_err(|_| Error::Format)
}

/// Append a character, escaped for XML text content.
fn push_escaped(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        other => out.push(other),
    }
}

/// Escape a string for an XML attribute.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}
