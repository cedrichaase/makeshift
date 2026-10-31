//! `section … --sketch NAME [--tol L] [--into FILE.shift [--apply ID]]`
//! (concept §3.4, T12): the section's loops as a rounded `sketch` block,
//! printed only after it is verified. The sketch goes into a scratch source
//! on the section's plane (`xz.offset(AT)`, whose (u, v) are the section's,
//! spec §6.2), is extruded 0.2 mm symmetrically about the plane, evaluated,
//! and cut by the same plane; its loops must lie within `--tol` of the
//! section's, both ways. `--into FILE` offers it as a rewrite of FILE (id
//! `sketch@LINE`): the block is inserted at the top level before the first
//! body (and the comments right above it), and FILE must still evaluate.

use std::path::Path;

use makeshift_eval::{Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel, Plane};
use makeshift_reverse::fmt::f3;
use makeshift_reverse::sketchfit::{self, SketchFitError, loops_distance, sketch_fit};
use makeshift_reverse::{Json, Seg};

use crate::reference::{CliError, CliResult};

/// Default verification tolerance, mm.
pub const DEFAULT_TOL: f64 = 0.01;
/// Thickness of the verification extrude, mm (symmetric about the plane).
const VERIFY_THICKNESS: &str = "0.2mm";

/// A verified sketch.
pub struct Verified {
    pub name: String,
    /// The `on:` plane as written.
    pub plane: String,
    /// The `sketch` block, formatted, one newline at the end.
    pub text: String,
    /// Largest distance between the sketch's section and the original's.
    pub max: f64,
    pub tol: f64,
}

/// The rewrite of `--into`.
pub struct Rewrite {
    pub id: String,
    pub line: usize,
    /// FILE with the sketch inserted.
    pub text: String,
}

/// The `on:` plane for a standard plane offset by `at` mm.
pub fn plane_text(plane: &str, at: f64) -> String {
    if at == 0.0 {
        plane.to_string()
    } else {
        format!("{plane}.offset({}mm)", sketchfit::num(at))
    }
}

/// Fit, then verify with the kernel. `Ok(Err(msg))` is a fit or
/// verification failure (exit 1, the message printed); `Err` stops the
/// command.
pub fn fit_and_verify(
    kernel: &mut OcctKernel,
    name: &str,
    plane: &str,
    at: f64,
    kplane: &Plane,
    loops: &[Vec<Seg>],
    tol: f64,
) -> CliResult<Result<Verified, String>> {
    let on = plane_text(plane, at);
    let fit = match sketch_fit(name, &on, loops) {
        Ok(f) => f,
        Err(e @ SketchFitError::BadName(_)) => {
            return Err(CliError::Usage(format!("`--sketch`: {e}")));
        }
        Err(e) => return Ok(Err(e.to_string())),
    };
    let src = format!(
        "makeshift 0.1\n\n{}\nbody verify\n  extrude {name} by: {VERIFY_THICKNESS} symmetric: true\n",
        fit.text
    );
    let outcome = match evaluate(kernel, &src, &Options::default()) {
        Ok(o) => o,
        Err(f) => {
            let msg = f
                .diagnostics
                .first()
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "it does not evaluate".into());
            return Ok(Err(format!(
                "the fitted sketch does not evaluate ({msg}); not printed:\n{}",
                fit.text
            )));
        }
    };
    let Some(shape) = outcome.bodies.first().and_then(|b| b.shape) else {
        return Ok(Err("the fitted sketch gives no solid; not printed".into()));
    };
    let raw = kernel
        .section(shape, kplane)
        .map_err(|e| CliError::Io(format!("verifying the sketch: {e}")))?;
    let got: Vec<Vec<Seg>> = raw
        .into_iter()
        .map(|l| {
            l.into_iter()
                .flat_map(crate::section::convert_seg)
                .collect()
        })
        .collect();
    let max = loops_distance(loops, &got);
    if !(max <= tol) {
        return Ok(Err(format!(
            "the fitted sketch's section is {} mm from the original (tol {} mm); not printed",
            if max.is_finite() {
                f3(max)
            } else {
                "inf".into()
            },
            f3(tol)
        )));
    }
    Ok(Ok(Verified {
        name: name.to_string(),
        plane: on,
        text: fit.text,
        max,
        tol,
    }))
}

/// Where the sketch goes in `src`: before the first top-level `body` and
/// the comment lines right above it, else at the end. Returns the byte
/// offset and the 1-based line the sketch starts on.
fn insertion_point(src: &str) -> (usize, usize) {
    let lines: Vec<&str> = src.split_inclusive('\n').collect();
    let mut offsets = Vec::with_capacity(lines.len());
    let mut off = 0;
    for l in &lines {
        offsets.push(off);
        off += l.len();
    }
    let Some(mut i) = lines.iter().position(|l| l.starts_with("body ")) else {
        return (src.len(), lines.len() + 1);
    };
    while i > 0 && lines[i - 1].starts_with('#') {
        i -= 1;
    }
    (offsets[i], i + 1)
}

/// Insert `v` into `file`'s source as a rewrite, and check that the result
/// evaluates. `Ok(Err(msg))`: not offered.
pub fn rewrite_into(
    kernel: &mut OcctKernel,
    file: &Path,
    v: &Verified,
) -> CliResult<Result<Rewrite, String>> {
    let name = file.display().to_string();
    let src = std::fs::read_to_string(file).map_err(|e| CliError::Io(format!("{name}: {e}")))?;
    let (at, line) = insertion_point(&src);
    let mut text = String::with_capacity(src.len() + v.text.len() + 2);
    text.push_str(&src[..at]);
    if at == src.len() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        if !text.is_empty() && !text.ends_with("\n\n") {
            text.push('\n');
        }
        let line = text.matches('\n').count() + 1;
        text.push_str(&v.text);
        return check_rewrite(kernel, file, text, line);
    }
    text.push_str(&v.text);
    text.push('\n');
    text.push_str(&src[at..]);
    check_rewrite(kernel, file, text, line)
}

fn check_rewrite(
    kernel: &mut OcctKernel,
    file: &Path,
    text: String,
    line: usize,
) -> CliResult<Result<Rewrite, String>> {
    let opts = Options {
        base_dir: Some(crate::base_dir(file)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    if let Err(f) = evaluate(kernel, &text, &opts) {
        let msg = f
            .diagnostics
            .first()
            .map(|d| d.message.clone())
            .unwrap_or_else(|| "it does not evaluate".into());
        return Ok(Err(format!(
            "{} with the sketch does not evaluate: {msg}",
            file.display()
        )));
    }
    Ok(Ok(Rewrite {
        id: format!("sketch@{line}"),
        line,
        text,
    }))
}

pub fn to_json(v: &Verified, file: Option<&Path>, rw: Option<&Result<Rewrite, String>>) -> Json {
    let rewrite = match (file, rw) {
        (Some(f), Some(Ok(r))) => Json::obj(vec![
            ("id", Json::str(r.id.clone())),
            ("file", Json::str(f.display().to_string())),
            ("line", Json::int(r.line)),
        ]),
        (Some(f), Some(Err(why))) => Json::obj(vec![
            ("id", Json::Null),
            ("file", Json::str(f.display().to_string())),
            ("why_not", Json::str(why.clone())),
        ]),
        _ => Json::Null,
    };
    Json::obj(vec![
        ("name", Json::str(v.name.clone())),
        ("on", Json::str(v.plane.clone())),
        ("text", Json::str(v.text.clone())),
        ("verified_max", Json::num(v.max)),
        ("tol", Json::num(v.tol)),
        ("rewrite", rewrite),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_before_the_first_body_and_its_comments() {
        let src = "makeshift 0.1\n\nx = 1mm\n\n# a plate\n# two lines\nbody plate\n  box size: (1, 1, 1)\n";
        let (at, line) = insertion_point(src);
        assert_eq!(&src[at..at + 9], "# a plate");
        assert_eq!(line, 5);
        let (at, line) = insertion_point("makeshift 0.1\n\nx = 1mm\n");
        assert_eq!(at, 23);
        assert_eq!(line, 4);
    }

    #[test]
    fn plane_text_offsets() {
        assert_eq!(plane_text("xz", 0.0), "xz");
        assert_eq!(plane_text("xy", -2.5), "xy.offset(-2.5mm)");
    }
}
