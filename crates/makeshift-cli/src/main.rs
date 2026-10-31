//! The `makeshift` command line tool.
//!
//! ```text
//! makeshift fmt [--check] [--stdout] FILES...
//! makeshift fmt --suggest-refs [--write] FILES...
//! makeshift check [--references] FILES...
//! makeshift intents FILE [--near] [--json] [--top N] [--apply ID] [-D name=value]...
//! makeshift intents --reference FILE [--json] [--top N] [--apply ID|all] [-D name=value]...
//! makeshift flex FILE [--param NAME=LO..HI]... [--steps N] [--json] [-D name=value]...
//! makeshift remedies FILE [--json] [--apply ID] [-D name=value]...
//! makeshift freehand STROKE.json [--source FILE] [--json] [--top N]
//! makeshift render FILE [-o OUT] [--out-dir DIR] [-D name=value]...
//! makeshift measure FILE [--json] [-D name=value]...
//! makeshift make FILE [--pin] [--out-dir DIR] [-D name=value]...
//! makeshift inspect FILE [--solid N | --body NAME] [--frame auto|ref|rx,ry,rz [--ref-of MODEL.shift [--ref-body NAME]]] [--faces | --group] [--nudge] [--json] [-D name=value]...
//! makeshift section FILE [--solid N | --body NAME] [--frame ..] --plane xy|xz|yz --at OFFSET [--against FILE2 ..] [--svg OUT] [--png OUT [--width PX]] [--json]
//! makeshift propose REF.step [--solid N | all] [--frame auto|rx,ry,rz] [--name NAME] [-o DRAFT.shift | --append MODEL.shift] [--json]
//! makeshift compare MODEL [--body NAME] [--ref REF.step [--solid N]] [--ref-frame rx,ry,rz] [--ref-move x,y,z] [--summary] [--deviation [--tol L] [--except REF]...] [--faces] [--heatmap OUT.3mf] [--json]
//! makeshift align MODEL [--body NAME] [--ref REF.step [--solid N]] [--json] [--apply ID]
//! makeshift explain MODEL (--line N | --ref EXPR --at LINE) [--json] [--png OUT.png [--view V] [--width PX]]
//! ```

mod align;
mod check;
mod compare;
mod explain;
mod flex;
mod freehand;
mod inspect;
mod intents;
mod intents_ref;
mod make;
mod measure;
mod propose;
mod reference;
mod remedies;
mod render;
mod render_view;
mod report;
mod section;
mod section_sketch;
mod suggest;

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use report::Reporter;

const USAGE: &str = "\
makeshift — text-first CAD for makers

Usage:
  makeshift fmt [--check] [--stdout] FILES...
      Format files in place (spec §12). With --check, only report files
      that are not formatted. With --stdout, print the result instead of
      writing it. `-` reads standard input and writes standard output.
  makeshift fmt --suggest-refs [--write] FILES...
      Evaluate each file and, for every fragile pick (`face_near`,
      `edge_near`, spec §8), propose the most stable reference that names
      the same faces or edges. With --write, apply them and format.
  makeshift check [--references] FILES...
      Report syntax errors and undefined names, and warn about a fillet or
      chamfer subject written with picks that no generator name or
      selector can name (the file is then evaluated). A file that uses
      manufacturing intent (requirements, a target, `make`, `for:`, spec
      §16) is also evaluated, and for each body its derived material (or
      stock) and settings, the process's design rules (minimum wall,
      overhangs, plate thickness) and every requirement's status are
      printed. With --references, every `reference` statement (spec §7.2)
      whose file is there is compared as `compare --deviation` does and
      fails beyond its `tol:`; a missing file is a warning. Without it,
      reference files are never read.
  makeshift intents FILE [--near] [--json] [--top N] [--apply ID] [-D name=value]...
      Evaluate FILE and list what its literals probably mean, best first:
      rewrites that state the relationship (a rect flush with another one,
      eight lines that are an octagon), each verified by evaluation. By
      default only rewrites that keep the shape exactly; --near also lists
      shapes drawn by eye made exact (they change the shape slightly).
      --apply ID writes one into FILE.
  makeshift intents --reference FILE [--json] [--top N] [--apply ID|all] [-D name=value]...
      Cleanup for a model re-made from a reference (a `propose` draft):
      a value written in several places or a feature's size as a `param`
      (repeated-literal, feature-size), a literal that is a param or
      half, twice, the sum or difference of params (derived), an unround
      value rounded to 0.05 mm (round-within-tol) or kept as a param marked
      \"Measured from the reference.\" (measured), mirrored extrudes as one
      half and `mirror` (symmetric). Each is verified: the bodies stay
      identical, or every changed body keeps its `reference` statement's
      max deviation within `tol:` and raises it by at most half of it.
      --apply all applies the best one, looks again, and repeats. --json
      gives `makeshift.intents-reference/1`.
  makeshift flex FILE [--param NAME=LO..HI]... [--steps N] [--json] [-D name=value]...
      Does the model survive changing its params? Each numeric param is set
      to ×0.9 and ×1.1 of its value, one at a time (whole numbers stay
      whole; literal min:/max: clamp, step: snaps), or --param sweeps one
      from LO to HI in --steps values (default 5). Each run reports whether
      every exported body is still as many valid solids as before (one,
      for a body that is one part), which statements fail (with lines) and
      which references resolve to a different number of faces or edges
      than before (spec §8.1). Exit 1 when a run breaks (no evaluation, or
      a body whose solid count or validity changed). --json gives
      `makeshift.flex/1`.
  makeshift remedies FILE [--json] [--apply ID] [-D name=value]...
      Evaluate FILE and list rewrites that fix the findings of its `make`
      targets' design rules (a wall too thin, an overhang, a plate that
      doesn't match the stock), each verified by evaluation. Geometry
      changes are linked to the target with `for:`. --apply ID writes one
      into FILE.
  makeshift freehand STROKE.json [--source FILE] [--json] [--top N]
      Recognise a stroke drawn with the app's Freehand tool and list what
      it could be written as, best first: a circle, a rect, a right
      triangle with its lock, ... The chip's copy button gives the JSON,
      {\"grid\": 1, \"points\": [[x, y], ...]} in sketch coordinates; `-`
      reads it from standard input. With --source, new line names avoid
      the names FILE already uses.
  makeshift render FILE [-o OUT] [--out-dir DIR] [-D name=value]... [--tolerance MM] [-q]
      Evaluate FILE and write its exports (spec §11). With -o, every
      exported body goes into OUT (.3mf, .stl or .step); otherwise each `export`
      names its file, written next to FILE or into --out-dir, and each
      `make` writes its process's files there (spec §16.3): `<body>.3mf`
      for fdm, with the derived settings for PrusaSlicer and OrcaSlicer,
      `<body>.svg` and `<body>.dxf` for laser, `<body>.stl` for resin,
      `.svg`, `.dxf` (a layer per depth) and `.step` for cnc_router,
      `.3mf` for sls and mjf, what a service takes for a service, and
      `<body>.order.md` for a service or when the target's profile asks
      for an order sheet (spec §16.7, §16.8). -D
      overrides a parameter, e.g. `-D wall=3mm`.
  makeshift render FILE --png OUT.png [--view iso|front|back|top|bottom|left|right]
                  [--width PX] [--height PX] [--body NAME] [--ghost] [--heatmap]
                  [--highlight REF] [-D name=value]...
      Draw the exported bodies (or --body NAME) as a PNG instead of
      writing exports: a software view, the same bytes for the same input.
      --ghost adds the body's `reference` solid, translucent, where the
      statement places it (and the moves and turns after it carry it);
      --heatmap colours the body by its signed distance to it (blue -tol,
      white, red +tol, the statement's `tol:`); --highlight REF marks the
      faces or edges a reference names on the finished body.
  makeshift measure FILE [--json] [-D name=value]...
      Evaluate FILE and print, for each exported body, its volume (mm3),
      surface area (mm2), bounding box (min, max, size in mm), solid and
      face counts and whether it passes BRepCheck. Volume, area and the
      box come from the exact B-rep (the box is the optimal one, without
      OCCT's enlargement tolerance), not from the mesh. Numbers have three
      decimals. --json prints a stable array of objects instead.
  makeshift make FILE [--pin] [--out-dir DIR] [-D name=value]...
      Write only the files of FILE's `make` statements. With --pin, write
      each `make`'s derived material (or stock) and settings into it as
      labels instead, so a new material table or profile can't change
      them; the result is verified by evaluation.
  makeshift inspect FILE [--solid N | --body NAME] [--frame auto|ref|rx,ry,rz]
                    [--ref-of MODEL.shift [--ref-body NAME]]
                    [--faces | --group] [--decode] [--features] [--nudge]
                    [--json] [-D name=value]...
      What a STEP file's solids (or a .shift file's exported bodies, or
      --body NAME) are made of: the STEP header, per solid volume, area,
      bbox, centre of mass, counts and validity, and mirror planes; faces
      one per line (--faces) or grouped by type and parameters with
      coplanar splits merged (--group); with two or more, relations of the
      first two (shared planes, parallel faces, minimum distance,
      interference volume, and with --nudge the common volume when the
      second moves by +-0.04..1 mm along x and z). --frame turns the input
      first, as `rotate by: (rx, ry, rz)` in degrees; --frame auto proposes
      frames that square the faces and uses the best; --frame ref takes a
      .shift file's bodies as they are at their `reference` statement, and
      a STEP file's solid placed as the statement of --ref-of MODEL.shift
      (--ref-body NAME when it has several) places it. --decode classifies
      every measured value in the frame (radii, plane offsets and
      distances, axis positions, tilt angles) as round, derived (a sum,
      difference or atan of two others, a hint only), relation (equal or
      symmetric), noise or unround (measured). --features lists feature
      candidates per solid with their faces and an evidence score:
      prisms, revolves, holes and bores, round and fillet families,
      chamfers, patterns and mirrors. STEP solids and .shift bodies print
      in the same schema, so the outputs diff.
  makeshift section FILE [--solid N | --body NAME] [--frame auto|ref|rx,ry,rz]
                    --plane xy|xz|yz --at OFFSET [--against FILE2
                    [--against-solid M | --against-body B] [--against-frame ..]]
                    [--svg OUT.svg] [--png OUT.png [--width PX]]
                    [--sketch NAME [--tol L] [--into FILE.shift [--apply ID]]] [--json]
      The section by the plane `xy`, `xz` or `yz` offset by OFFSET mm along
      its normal (as `xz.offset(OFFSET)`), as closed loops of lines and
      arcs in the plane's sketch coordinates (spec §6.2): outer loops
      counter-clockwise, holes after. --svg / --png draw it (with --against,
      both sections and their difference hatched). --frame ref, with
      --ref-of/--ref-body (and --against-ref-of/--against-ref-body), as for
      inspect. Nothing is written unless an output path is given.
      --sketch NAME prints the loops as a `sketch NAME on: PLANE` block of
      lines and arcs with rounded values, verified first: the sketch is
      evaluated and extruded on the same plane, and its section must lie
      within --tol (default 0.01mm) of this one both ways. A B-spline
      (sampled) piece is refused as `unsupported` (exit 1). --into FILE
      offers it as a rewrite of FILE (id `sketch@LINE`, before the first
      body; FILE must still evaluate); --apply ID writes it.
  makeshift propose REF.step [--solid N | all] [--frame auto|rx,ry,rz] [--name NAME]
                    [-o DRAFT.shift | --append MODEL.shift] [--json]
      Write a draft .shift from a STEP file (concept §3.12): per solid, a
      body with a `reference` statement (rotate: the frame, auto by
      default), its prism along a frame axis as verified sketches and
      extrudes (one per slab between the planes across the axis), full
      holes across it as subtracted cylinders, round and fillet families
      across it as `fillet` statements (largest first, before the cuts)
      where the reference writer names their edges, params for values in
      more than one place, and `# TODO` comments with the faces of what it
      does not express. Each addition is kept only while the draft
      evaluates. The draft is formatted, evaluated and compared with the
      reference (volume, common volume, max deviation); the comparison
      goes to stderr. Without -o or --append the draft goes to stdout.
      --json gives makeshift.propose/1 with the text and the comparison.
  makeshift compare MODEL [--body NAME] [--ref REF.step [--solid N]]
                    [--ref-frame rx,ry,rz] [--ref-move x,y,z] [--summary]
                    [--deviation [--tol L] [--except REF]...] [--faces]
                    [--heatmap OUT.3mf] [--json] [-D name=value]...
      Compare each body that has a `reference` statement (spec §7.2; --body
      picks one) with the solid it names: the body as it is at the
      statement against the solid turned by `rotate:` and moved by `move:`.
      --ref, --solid, --ref-frame (as `rotate by:`), --ref-move and --tol
      override the statement; without a statement, --ref is needed and the
      final body (or a STEP solid, --model-solid N) is compared. Prints
      volume, area, size, face counts by type (coplanar splits merged),
      validity, and the common volume with model-ref and ref-model.
      --deviation also samples both surfaces, prints the signed distances
      both ways (histogram, p50/p95/p99, max re-measured exactly) and the
      regions over the tolerance (--tol, else the statement's `tol:`, else
      0.05mm) by face: the model face as a stable reference with the line
      that made it, and the reference face. It fails (exit 1) when a region
      outside the excepted faces (the statement's `except:`, --except with
      a face reference or a face index) is over the tolerance. --faces
      matches faces by type and parameters. --heatmap writes the model's
      mesh coloured by deviation (blue -tol, white, red +tol) as a separate
      debug 3MF, never into an export. --json gives makeshift.compare/2.
  makeshift align MODEL [--body NAME] [--ref REF.step [--solid N]] [--json]
                  [--apply ID] [-D name=value]...
      Find the `rotate:` and `move:` that lay each `reference` statement's
      solid onto the body at the statement (--body picks one): guesses
      from principal axes, the current pose and frame proposals, an
      iterative closest point fit, snapped to round values (15deg, 1deg,
      0.1deg; 0.5, 0.1, 0.01mm) within the fit's noise. Offered as a
      rewrite of the statement (id `align@LINE`), verified: the deviation
      (largest distance both ways, outside `except:`) with the new pose is
      not worse than with the current one. A mirror image is reported,
      never offered (exit 1). Without a statement, --ref names the file
      and the pose is printed as --ref-frame/--ref-move flags and as a
      statement to paste. --apply ID writes the rewrite into MODEL.
      --json gives makeshift.align/1.
  makeshift explain MODEL (--line N | --ref EXPR --at LINE) [--json]
                    [--png OUT.png [--view iso|front|back|top|bottom|left|right]
                    [--width PX]] [-D name=value]...
      What each face or edge reference on line N (or EXPR) resolves to at
      its point of use (the body before the statement): how many faces or
      edges, each with type, centre and area or length, the most stable
      name the reference writer finds for the selection and for each
      element, and whether it differs from what is written (a pick, a
      selector that names them only while nothing else matches). --png
      draws the body there with the selection highlighted. --json gives
      makeshift.explain/1.

Machine and service profiles (`fdm via: \"creality/k1\"`, `service via:
\"generic/sls-pa12\"`) are looked up in profiles/
next to the file, then in $MAKESHIFT_PROFILES (default
~/.config/makeshift/profiles), then among the bundled ones.

Directories are searched for *.shift files. Exit status: 0 when everything
is fine, 1 when there are problems, 2 for usage errors.";

/// Exit status of a reverse-engineering command (and `render --png`).
fn reverse_exit(r: reference::CliResult<bool>) -> ExitCode {
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) | Err(reference::CliError::Failed) => ExitCode::from(1),
        Err(reference::CliError::Usage(m)) => {
            eprintln!("error: {m}\n\n{USAGE}");
            ExitCode::from(2)
        }
        Err(reference::CliError::Io(m)) => {
            eprintln!("error: {m}");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut reporter = Reporter::new(std::io::stderr().is_terminal());
    let result = match cmd.as_str() {
        "fmt" => fmt(rest, &mut reporter),
        "check" => check(rest, &mut reporter),
        "intents" => intents::intents(rest, &mut reporter),
        "remedies" => remedies::remedies(rest, &mut reporter),
        "flex" => flex::flex(rest, &mut reporter),
        "freehand" => freehand::freehand(rest),
        "render" if rest.iter().any(|a| a == "--png") => {
            return reverse_exit(render_view::render(rest, &mut reporter));
        }
        "render" => render::render(rest, &mut reporter),
        "measure" => measure::measure(rest, &mut reporter),
        "make" => make::make(rest, &mut reporter),
        "inspect" | "section" | "propose" | "compare" | "align" | "explain" => {
            let r = match cmd.as_str() {
                "inspect" => inspect::inspect(rest, &mut reporter),
                "section" => section::section(rest, &mut reporter),
                "propose" => propose::propose(rest, &mut reporter),
                "align" => align::align(rest, &mut reporter),
                "explain" => explain::explain(rest, &mut reporter),
                _ => compare::compare(rest, &mut reporter),
            };
            return reverse_exit(r);
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        "-V" | "--version" => {
            println!(
                "makeshift {} (language {})",
                env!("CARGO_PKG_VERSION"),
                makeshift_syntax::LANGUAGE_VERSION
            );
            return ExitCode::SUCCESS;
        }
        other => Err(format!("unknown command `{other}`")),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(msg) => {
            eprintln!("error: {msg}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Whether a file uses manufacturing intent (spec §16). Only such files
/// are evaluated by `check`: a plain geometry file is checked exactly as
/// before (P0 of ADR 0006).
fn uses_intent(parse: &makeshift_syntax::Parse) -> bool {
    use makeshift_syntax::ast::{self, AstNode};
    parse.syntax().descendants().any(|n| {
        ast::Command::cast(n.clone())
            .and_then(|c| c.head())
            .is_some_and(|h| makeshift_eval::manufacture::is_intent_command(h.text()))
            || ast::Label::cast(n)
                .and_then(|l| l.name())
                .is_some_and(|t| t.text() == makeshift_syntax::signatures::FOR_LABEL)
    })
}

/// Whether a file has a `reference` statement (spec §7.2).
fn uses_references(parse: &makeshift_syntax::Parse) -> bool {
    use makeshift_syntax::ast::{self, AstNode};
    parse.syntax().descendants().any(|n| {
        ast::Command::cast(n)
            .and_then(|c| c.head())
            .is_some_and(|h| h.text() == "reference")
    })
}

/// Evaluates an intent file and prints its report on standard output.
/// Returns the numbers of errors and warnings.
fn intent_report(input: &Input, name: &str, src: &str, reporter: &mut Reporter) -> (usize, usize) {
    let mut kernel = makeshift_kernel::OcctKernel::new();
    let opts = makeshift_eval::Options {
        base_dir: Some(input.base_dir()),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    match makeshift_eval::evaluate(&mut kernel, src, &opts) {
        Err(f) => {
            reporter.eval_diagnostics(name, src, &f.diagnostics);
            let e = f.diagnostics.iter().filter(|d| d.is_error()).count();
            (e, f.diagnostics.len() - e)
        }
        Ok(o) => {
            reporter.eval_diagnostics(name, src, &o.warnings);
            let text = makeshift_make::render(&o.intent);
            if !text.is_empty() {
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "{name}:");
                let _ = write!(out, "{text}");
            }
            (0, o.warnings.len())
        }
    }
}

/// `check`'s lint for fillet and chamfer subjects that only picks can name
/// (concept §3.10). Evaluates the file only when it has a picked subject;
/// a file that doesn't evaluate is left to the other checks. Returns the
/// number of warnings.
fn pick_lint(input: &Input, name: &str, src: &str, reporter: &mut Reporter) -> usize {
    let mut kernel = makeshift_kernel::OcctKernel::new();
    let opts = makeshift_eval::Options {
        base_dir: Some(input.base_dir()),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    match makeshift_eval::explain::pick_only_subjects(&mut kernel, src, &opts) {
        Ok(ws) => {
            reporter.eval_diagnostics(name, src, &ws);
            ws.len()
        }
        Err(_) => 0,
    }
}

/// The user's machine profiles (spec §16.7): `$MAKESHIFT_PROFILES`, else
/// `$XDG_CONFIG_HOME/makeshift/profiles`, else
/// `~/.config/makeshift/profiles`.
pub(crate) fn user_profiles() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    var("MAKESHIFT_PROFILES")
        .or_else(|| var("XDG_CONFIG_HOME").map(|c| c.join("makeshift/profiles")))
        .or_else(|| var("HOME").map(|h| h.join(".config/makeshift/profiles")))
}

/// A source to process: a path, or `-` for standard input.
/// The directory of a `.shift` file, which its relative file names are
/// relative to.
fn base_dir(path: &std::path::Path) -> PathBuf {
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

enum Input {
    Stdin,
    File(PathBuf),
}

impl Input {
    fn name(&self) -> String {
        match self {
            Input::Stdin => "<stdin>".to_string(),
            Input::File(p) => p.display().to_string(),
        }
    }

    /// The directory relative file names in the source are relative to
    /// (`svg "logo.svg"`): the file's, or the working directory for stdin.
    fn base_dir(&self) -> PathBuf {
        match self {
            Input::Stdin => PathBuf::from("."),
            Input::File(p) => base_dir(p),
        }
    }

    fn read(&self) -> Result<String, String> {
        match self {
            Input::Stdin => {
                let mut s = String::new();
                std::io::stdin()
                    .read_to_string(&mut s)
                    .map_err(|e| format!("<stdin>: {e}"))?;
                Ok(s)
            }
            Input::File(p) => {
                std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
            }
        }
    }
}

/// Splits flags from file arguments and expands directories.
fn inputs(args: &[String], flags: &[&str]) -> Result<(Vec<String>, Vec<Input>), String> {
    let mut seen_flags = Vec::new();
    let mut files = Vec::new();
    for a in args {
        if a == "-" {
            files.push(Input::Stdin);
        } else if a.starts_with('-') {
            if !flags.contains(&a.as_str()) {
                return Err(format!("unknown option `{a}`"));
            }
            seen_flags.push(a.clone());
        } else {
            let p = Path::new(a);
            if p.is_dir() {
                let mut found = Vec::new();
                collect_shift_files(p, &mut found).map_err(|e| format!("{a}: {e}"))?;
                found.sort();
                files.extend(found.into_iter().map(Input::File));
            } else {
                files.push(Input::File(p.to_path_buf()));
            }
        }
    }
    if files.is_empty() {
        return Err("no input files".to_string());
    }
    Ok((seen_flags, files))
}

fn collect_shift_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_shift_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "shift") {
            out.push(path);
        }
    }
    Ok(())
}

fn fmt(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    let (flags, files) = inputs(args, &["--check", "--stdout", "--suggest-refs", "--write"])?;
    if flags.iter().any(|f| f == "--suggest-refs") {
        let write = flags.iter().any(|f| f == "--write");
        if flags.iter().any(|f| f == "--check" || f == "--stdout") {
            return Err("`--suggest-refs` cannot be combined with --check or --stdout".into());
        }
        return suggest::suggest_refs(&files, write, reporter);
    }
    if flags.iter().any(|f| f == "--write") {
        return Err("`--write` only applies to `--suggest-refs`".into());
    }
    let check_only = flags.iter().any(|f| f == "--check");
    let to_stdout = flags.iter().any(|f| f == "--stdout");
    let mut ok = true;
    let mut unformatted = 0;
    for input in &files {
        let name = input.name();
        let src = match input.read() {
            Ok(s) => s,
            Err(e) => {
                reporter.plain_error(&e);
                ok = false;
                continue;
            }
        };
        match makeshift_fmt::format(&src) {
            Ok(out) => {
                let changed = out != src;
                if check_only {
                    if changed {
                        unformatted += 1;
                        ok = false;
                        reporter.not_formatted(&name, &src, &out);
                    }
                } else if to_stdout || matches!(input, Input::Stdin) {
                    std::io::stdout()
                        .write_all(out.as_bytes())
                        .map_err(|e| e.to_string())?;
                } else if changed && let Input::File(p) = input {
                    std::fs::write(p, &out).map_err(|e| format!("{name}: {e}"))?;
                    reporter.note(&format!("formatted {name}"));
                }
            }
            Err(makeshift_fmt::FormatError::Syntax(errors)) => {
                ok = false;
                reporter.syntax_errors(&name, &src, &errors);
                reporter.note(&format!("{name}: not formatted because of syntax errors"));
            }
            Err(e @ makeshift_fmt::FormatError::Internal(_)) => {
                ok = false;
                reporter.plain_error(&format!("{name}: {e}"));
            }
        }
    }
    if check_only && unformatted > 0 {
        reporter.note(&format!(
            "{unformatted} of {} file(s) need formatting; run `makeshift fmt`",
            files.len()
        ));
    }
    Ok(ok)
}

fn check(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    let (flags, files) = inputs(args, &["--references"])?;
    let references = flags.iter().any(|f| f == "--references");
    let mut errors = 0;
    let mut warnings = 0;
    let mut bad_files = 0;
    for input in &files {
        let name = input.name();
        let src = match input.read() {
            Ok(s) => s,
            Err(e) => {
                reporter.plain_error(&e);
                errors += 1;
                bad_files += 1;
                continue;
            }
        };
        let parse = makeshift_syntax::parse(&src);
        let mut file_errors = parse.errors().len();
        reporter.syntax_errors(&name, &src, parse.errors());
        if parse.errors().is_empty() {
            let problems = check::check(&parse);
            for p in &problems {
                if p.is_error() {
                    file_errors += 1;
                } else {
                    warnings += 1;
                }
            }
            reporter.problems(&name, &src, &problems);
            if !problems.iter().any(|p| p.is_error())
                && !makeshift_eval::explain::picked_subjects(&src).is_empty()
            {
                warnings += pick_lint(input, &name, &src, reporter);
            }
            if !problems.iter().any(|p| p.is_error()) && uses_intent(&parse) {
                let (e, w) = intent_report(input, &name, &src, reporter);
                file_errors += e;
                warnings += w;
            }
            if references && file_errors == 0 && uses_references(&parse) {
                let path = match input {
                    Input::File(p) => p.clone(),
                    Input::Stdin => PathBuf::from("<stdin>"),
                };
                let (e, w) =
                    compare::check_references(&path, &name, &src, input.base_dir(), reporter);
                file_errors += e;
                warnings += w;
            }
        }
        if file_errors > 0 {
            bad_files += 1;
        }
        errors += file_errors;
    }
    let n = files.len();
    if errors == 0 {
        let w = if warnings > 0 {
            format!(", {warnings} warning(s)")
        } else {
            String::new()
        };
        reporter.note(&format!(
            "ok ({n} file{}{w})",
            if n == 1 { "" } else { "s" }
        ));
    } else {
        reporter.note(&format!("{errors} error(s) in {bad_files} of {n} file(s)"));
    }
    Ok(errors == 0)
}
