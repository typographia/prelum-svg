//! Scene to SVG.
//!
//! The writer is a dumb serialiser: no layout, no measurement, no font access
//! (`docs/07-spec.md` 8.2).  Every coordinate it prints was resolved by the
//! layout, and every number is the one `print_scaled` gives, so the SVG agrees
//! with the transcript digit for digit.
//!
//! One `<svg>` element per page, split at the scene's page breaks.  A rule is
//! a `<rect>`; a text run is one `<text>` element carrying the string, the
//! baseline and the font, which is the selectable, accessible default.
//! Outlines (`--outlines`) and font embedding are the next slice: they need
//! the glyph outlines, which the TFM does not have.

use core::fmt::{self, Write};

use prelum_box::print_scaled;
use prelum_scene::{FontId, Op, PageSize, Scene};

/// Why a scene could not be written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The scene has ops after its last page break, so the last page has no
    /// size.  A scene built by `Scene::from_page` never does this.
    UnterminatedPage,
    /// A glyph's code has no character in the output encoding.  Text mode
    /// writes characters, so it cannot write a ligature glyph; the outlines
    /// mode will.
    NoUnicode {
        /// The font the glyph is set in.
        font: FontId,
        /// The code that has no character.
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
            Error::Format => f.write_str("the output sink failed"),
        }
    }
}

impl std::error::Error for Error {}

/// Write a scene as one SVG document.
///
/// # Errors
///
/// Fails when the scene is unterminated, when a glyph has no character in the
/// output encoding, or when the sink fails.
pub fn write(scene: &Scene, out: &mut dyn Write) -> Result<(), Error> {
    put(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")?;
    for page in scene.pages() {
        let size = page.size.ok_or(Error::UnterminatedPage)?;
        write_page(scene, size, page.ops, out)?;
    }
    Ok(())
}

/// One page: the header, the ops, and the closing tag.
fn write_page(scene: &Scene, size: PageSize, ops: &[Op], out: &mut dyn Write) -> Result<(), Error> {
    let width = print_scaled(size.width);
    let height = print_scaled(size.height);
    put(
        out,
        &format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"{width}pt\" height=\"{height}pt\" viewBox=\"0 0 {width} {height}\">\n"
        ),
    )?;
    for op in ops {
        write_op(scene, op, out)?;
    }
    put(out, "</svg>\n")
}

/// One op.
fn write_op(scene: &Scene, op: &Op, out: &mut dyn Write) -> Result<(), Error> {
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
