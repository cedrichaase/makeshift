//! `makeshift compare MODEL [--body NAME | --model-solid N] --ref REF
//! [--solid N | --ref-body NAME] [--ref-frame rx,ry,rz] [--ref-move x,y,z]
//! [--summary] [--json] [-D name=value]...`
//!
//! MODEL and REF are each a `.shift` or a STEP file; `--solid` picks the
//! reference's solid (the usual case: a `.shift` model against a STEP).
//!
//! Phase 1 of concept §3.5 (T3): the summary. The reference is turned into
//! the model's frame by `--ref-frame` (as `rotate by:`) and then moved by
//! `--ref-move`, as the future `reference` statement will (concept §3.6);
//! then volume, area, size, face counts (coplanar splits merged), validity,
//! and the common volume with both differences are printed.

use std::path::PathBuf;

use makeshift_kernel::OcctKernel;
use makeshift_reverse::{Frame, Json, compare_summary};

use crate::reference::{self as r, CliError, CliResult, Select};
use crate::report::Reporter;

pub fn compare(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut model = None::<PathBuf>;
    let mut model_sel = Select::default();
    let mut reference = None::<PathBuf>;
    let mut ref_sel = Select::default();
    let mut ref_frame = Frame::identity();
    let mut ref_move = [0.0; 3];
    let mut json = false;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--body" => model_sel.body = Some(r::value(&mut it, a)?),
            "--model-solid" => model_sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--ref" => reference = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--solid" => ref_sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--ref-body" => ref_sel.body = Some(r::value(&mut it, a)?),
            "--ref-frame" => {
                let v = r::value(&mut it, a)?;
                if v.trim() == "auto" || v.trim() == "ref" {
                    return r::usage(format!(
                        "unsupported: `--ref-frame {}` (phase 2: `align` and the reference statement)",
                        v.trim()
                    ));
                }
                ref_frame = Frame::parse(&v).map_err(CliError::Usage)?;
            }
            "--ref-move" => ref_move = r::parse_triple(a, &r::value(&mut it, a)?)?,
            "--summary" => {}
            "--json" => json = true,
            "--deviation" | "--faces" | "--tol" | "--heatmap" | "--except" => {
                return r::usage(format!("unsupported: `compare {a}` (phase 2)"));
            }
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut model, "compare", s)?;
            }
        }
    }
    let Some(model_path) = model else {
        return r::usage("no model file");
    };
    let Some(ref_path) = reference else {
        return r::usage("`compare` needs `--ref REF.step` (the `reference` statement is phase 2)");
    };
    let mut kernel = OcctKernel::new();
    let m = r::load(&mut kernel, &model_path, &model_sel, &overrides, reporter)?;
    let m_item = one(
        &m,
        if m.is_step() {
            "--model-solid N"
        } else {
            "--body NAME"
        },
    )?;
    let rf = r::load(&mut kernel, &ref_path, &ref_sel, &overrides, reporter)?;
    let r_item = one(
        &rf,
        if rf.is_step() {
            "--solid N"
        } else {
            "--ref-body NAME"
        },
    )?;
    for w in m
        .warnings
        .iter()
        .map(|w| (&m.name, w))
        .chain(rf.warnings.iter().map(|w| (&rf.name, w)))
    {
        reporter.note(&format!("warning: {}: {}", w.0, w.1));
    }

    let rs = r::rotate(&mut kernel, r_item.shape, &ref_frame)?;
    let rs = r::translate(&mut kernel, rs, ref_move)?;
    let mut r_label_item = r_item.clone();
    r_label_item.label = format!("{} {}", rf.name, r_item.label);
    let ref_solid = r::to_solid(&kernel, &r_label_item, rs)?;
    let mut m_label_item = m_item.clone();
    if m.is_step() {
        m_label_item.label = format!("{} {}", m.name, m_item.label);
    }
    let model_solid = r::to_solid(&kernel, &m_label_item, m_item.shape)?;
    let common = match r::common_volume(&mut kernel, m_item.shape, rs) {
        Ok(v) => Some(v),
        Err(e) => {
            reporter.note(&format!("warning: common volume: {e}"));
            None
        }
    };
    let summary = compare_summary(&ref_solid, &model_solid, common);
    let placement = format!(
        "reference turned by {} then moved by {}",
        r::frame_text(&ref_frame),
        makeshift_reverse::fmt::v3c(ref_move)
    );
    if json {
        let j = Json::obj(vec![
            ("schema", Json::str("makeshift.compare/1")),
            ("model", Json::str(m.name.clone())),
            ("body", Json::str(m_item.label.clone())),
            ("reference", Json::str(rf.name.clone())),
            ("solid", Json::int(r_item.index)),
            ("ref_frame", r::frame_json(&ref_frame)),
            ("ref_move", Json::vec3(ref_move)),
            ("summary", summary.to_json()),
        ]);
        print!("{}", j.render());
    } else {
        print!("{}", summary.render_text());
        println!("  ({placement})");
    }
    Ok(true)
}

/// The one solid or body to compare.
fn one<'a>(l: &'a r::Loaded, flag: &str) -> CliResult<&'a r::Item> {
    match l.items.as_slice() {
        [one] => Ok(one),
        many => r::io(format!(
            "{}: {} {}; choose one with `{flag}` ({})",
            l.name,
            many.len(),
            if l.is_step() {
                "solids"
            } else {
                "exported bodies"
            },
            many.iter()
                .map(|i| i.label.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}
