//! `makeshift measure FILE [--json] [-D name=value]...`
//!
//! Evaluates the file and prints, for each exported body, what the kernel
//! knows about its B-rep: volume, surface area, bounding box, solid and face
//! counts and validity. Nothing is meshed, so the numbers are exact (the box
//! is OCCT's optimal one, without enlargement tolerance).

use std::path::PathBuf;

use makeshift_eval::render::exported;
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};

use crate::report::Reporter;

struct Measure {
    name: String,
    volume: f64,
    area: f64,
    min: [f64; 3],
    max: [f64; 3],
    solids: u32,
    faces: usize,
    valid: bool,
}

/// Three decimals, never `-0.000`.
fn r3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn f3(v: f64) -> String {
    format!("{:.3}", r3(v))
}

pub fn measure(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    let mut file = None;
    let mut json = false;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "-D" => {
                let kv = it.next().ok_or("`-D` needs a value")?;
                overrides.push(crate::render::split_define(kv)?);
            }
            s if s.starts_with("-D") && s.len() > 2 => {
                overrides.push(crate::render::split_define(&s[2..])?)
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => {
                if file.is_some() {
                    return Err("`measure` takes one file".into());
                }
                file = Some(PathBuf::from(s));
            }
        }
    }
    let Some(path) = file else {
        return Err("no input file".into());
    };
    let name = path.display().to_string();
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
    let mut kernel = OcctKernel::new();
    let opts = Options {
        overrides,
        base_dir: Some(crate::base_dir(&path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let outcome = match evaluate(&mut kernel, &src, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(&name, &src, &f.diagnostics);
            return Ok(false);
        }
    };
    reporter.eval_diagnostics(&name, &src, &outcome.warnings);
    let mut all = Vec::new();
    let mut ok = true;
    for (b, on) in outcome.bodies.iter().zip(exported(&outcome)) {
        let (true, Some(s)) = (on, b.shape) else {
            continue;
        };
        let m = (|| -> Result<Measure, makeshift_kernel::KernelError> {
            let (min, max) = kernel.bbox(s)?;
            Ok(Measure {
                name: b.name.clone(),
                volume: kernel.volume(s)?,
                area: kernel.surface_area(s)?,
                min,
                max,
                solids: kernel.solid_count(s)?,
                faces: kernel.faces(s)?.len(),
                valid: kernel.is_valid(s)?,
            })
        })();
        match m {
            Ok(m) => all.push(m),
            Err(e) => {
                eprintln!("error: {name}: body `{}`: {e}", b.name);
                ok = false;
            }
        }
    }
    if json {
        let arr: Vec<serde_json::Value> = all
            .iter()
            .map(|m| {
                let v3 = |a: [f64; 3]| serde_json::json!([r3(a[0]), r3(a[1]), r3(a[2])]);
                serde_json::json!({
                    "name": m.name,
                    "volume": r3(m.volume),
                    "area": r3(m.area),
                    "bbox_min": v3(m.min),
                    "bbox_max": v3(m.max),
                    "size": v3([m.max[0] - m.min[0], m.max[1] - m.min[1], m.max[2] - m.min[2]]),
                    "solids": m.solids,
                    "faces": m.faces,
                    "valid": m.valid,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr).unwrap());
    } else {
        for (i, m) in all.iter().enumerate() {
            if i > 0 {
                println!();
            }
            let tri = |a: [f64; 3]| format!("{}  {}  {}", f3(a[0]), f3(a[1]), f3(a[2]));
            println!("body {}", m.name);
            println!("  volume    {} mm3", f3(m.volume));
            println!("  area      {} mm2", f3(m.area));
            println!("  bbox min  {}", tri(m.min));
            println!("  bbox max  {}", tri(m.max));
            println!(
                "  size      {}",
                tri([
                    m.max[0] - m.min[0],
                    m.max[1] - m.min[1],
                    m.max[2] - m.min[2]
                ])
            );
            println!("  solids    {}", m.solids);
            println!("  faces     {}", m.faces);
            println!("  valid     {}", if m.valid { "yes" } else { "NO" });
        }
    }
    Ok(ok)
}
