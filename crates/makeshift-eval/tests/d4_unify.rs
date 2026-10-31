//! Decision D4 (concept `docs/design/reverse-engineering.md` §8.1): what
//! would merging coplanar faces after every `join` / `subtract` /
//! `intersect` change? `Options::unify_booleans` is an experimental switch,
//! off by default; this file checks it and measures the corpus with it.
//!
//! The measurement prints a Markdown table (ignored by default, it
//! evaluates the corpus twice):
//!
//! ```sh
//! cargo test -p makeshift-eval --release --test d4_unify -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};

use makeshift_eval::{Options, Outcome, Unify, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn opts(unify: Unify, dir: &Path) -> Options {
    Options {
        base_dir: Some(dir.to_path_buf()),
        unify,
        ..Default::default()
    }
}

fn faces(k: &dyn Kernel, o: &Outcome, body: &str) -> usize {
    let b = o.bodies.iter().find(|b| b.name == body).unwrap();
    k.faces(b.shape.unwrap()).unwrap().len()
}

#[test]
fn unify_after_a_boolean_merges_the_split_faces() {
    // two boxes side by side: the join leaves the top (and others) split
    let src = "makeshift 0.1

body tool
  box size: (10, 10, 5) at: (10, 0, 0) anchor: bottom_left

body b
  box size: (10, 10, 5) anchor: bottom_left
  join tool
  t = b.faces.where(normal: z)

export b
";
    let dir = examples();
    let mut k0 = OcctKernel::new();
    let mut k1 = OcctKernel::new();
    let off = evaluate(&mut k0, src, &opts(Unify::Off, &dir)).unwrap();
    let on = evaluate(&mut k1, src, &opts(Unify::BodyBooleans, &dir)).unwrap();
    assert_eq!(faces(&k0, &off, "b"), 10);
    assert_eq!(faces(&k1, &on, "b"), 6);
    let vol = |k: &dyn Kernel, o: &Outcome| {
        k.volume(
            o.bodies
                .iter()
                .find(|b| b.name == "b")
                .unwrap()
                .shape
                .unwrap(),
        )
        .unwrap()
    };
    assert!((vol(&k0, &off) - vol(&k1, &on)).abs() < 1e-6);
    // the default is off: Options::default() leaves the split
    assert_eq!(Options::default().unify, Unify::Off);
    // every boolean: the second box of one body fused onto the first
    let src = "makeshift 0.1

body b
  box size: (10, 10, 5) anchor: bottom_left
  box size: (10, 10, 5) at: (10, 0, 0) anchor: bottom_left

export b
";
    let mut k2 = OcctKernel::new();
    let mut k3 = OcctKernel::new();
    let mut k4 = OcctKernel::new();
    let off = evaluate(&mut k2, src, &opts(Unify::Off, &dir)).unwrap();
    let body = evaluate(&mut k3, src, &opts(Unify::BodyBooleans, &dir)).unwrap();
    let all = evaluate(&mut k4, src, &opts(Unify::AllBooleans, &dir)).unwrap();
    assert_eq!(faces(&k2, &off, "b"), 10);
    assert_eq!(faces(&k3, &body, "b"), 10);
    assert_eq!(faces(&k4, &all, "b"), 6);
}

/// A face or edge by geometry, rounded to 1e-3.
fn key(v: &[f64]) -> Vec<i64> {
    v.iter().map(|x| (x * 1e3).round() as i64).collect()
}

/// What each reference of the source resolves to in its body's final
/// shape, by geometry (areas and centroids, lengths and midpoints), keyed
/// by its range.
fn resolved(k: &dyn Kernel, o: &Outcome) -> Vec<(String, Vec<Vec<i64>>)> {
    let mut out = Vec::new();
    for r in &o.refs {
        let Some(shape) = o.bodies.get(r.body).and_then(|b| b.shape) else {
            continue;
        };
        let fs = k.faces(shape).unwrap_or_default();
        let es = k.edges(shape).unwrap_or_default();
        let mut g: Vec<Vec<i64>> = Vec::new();
        for &f in &r.faces {
            if let Some(i) = fs.get(f as usize) {
                let c = i.centroid;
                g.push(key(&[0.0, i.area, c[0], c[1], c[2]]));
            }
        }
        for &e in &r.edges {
            if let Some(i) = es.get(e as usize) {
                let m = i.mid;
                g.push(key(&[1.0, i.length, m[0], m[1], m[2]]));
            }
        }
        g.sort();
        out.push((format!("{:?}@{}", r.range, r.body), g));
    }
    out
}

#[test]
#[ignore = "measurement: evaluates the corpus three times; run with --ignored --nocapture"]
fn d4_measure_the_corpus() {
    for mode in [Unify::BodyBooleans, Unify::AllBooleans] {
        println!("\n{mode:?}\n");
        measure(mode);
    }
}

fn measure(mode: Unify) {
    let dir = examples();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "shift"))
        .collect();
    files.sort();
    println!(
        "| Example | Booleans | Faces (off → on) | Bodies changed | Refs at end changed | Refs at use changed | Failing statements | Max volume Δ (mm³) |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let mut tot = [0usize; 9];
    let mut worst_vol: f64 = 0.0;
    let mut counts_sum = 0usize;
    for p in files {
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(&p).unwrap();
        let booleans = makeshift_syntax::parse(&src)
            .syntax()
            .descendants()
            .filter_map(<makeshift_syntax::ast::Command as makeshift_syntax::ast::AstNode>::cast)
            .filter(|c| {
                c.head()
                    .is_some_and(|h| matches!(h.text(), "join" | "subtract" | "intersect"))
            })
            .count();
        let mut k0 = OcctKernel::new();
        let mut k1 = OcctKernel::new();
        let off = evaluate(&mut k0, &src, &opts(Unify::Off, &dir)).expect("corpus evaluates");
        let on = match evaluate(&mut k1, &src, &opts(mode, &dir)) {
            Ok(o) => o,
            Err(f) => {
                let lines: Vec<String> = f
                    .diagnostics
                    .iter()
                    .filter(|d| d.is_error())
                    .map(|d| {
                        let l = src[..usize::from(d.range.start())].matches('\n').count() + 1;
                        format!("line {l}: {}", d.message)
                    })
                    .collect();
                println!(
                    "| {name} | {booleans} | — | — | — | — | {} | — |",
                    lines.join("; ")
                );
                tot[0] += booleans;
                tot[5] += lines.len();
                continue;
            }
        };
        let (mut f0, mut f1, mut changed) = (0, 0, 0);
        let mut vol: f64 = 0.0;
        for (b0, b1) in off.bodies.iter().zip(&on.bodies) {
            assert_eq!(b0.name, b1.name);
            let (Some(s0), Some(s1)) = (b0.shape, b1.shape) else {
                continue;
            };
            let a = k0.faces(s0).unwrap().len();
            let b = k1.faces(s1).unwrap().len();
            f0 += a;
            f1 += b;
            if a != b {
                changed += 1;
            }
            let dv = (k0.volume(s0).unwrap() - k1.volume(s1).unwrap()).abs();
            vol = vol.max(dv);
        }
        let r0 = resolved(&k0, &off);
        let r1 = resolved(&k1, &on);
        let refs_total = r0.len();
        let refs_changed = r0
            .iter()
            .filter(|(key, g)| {
                r1.iter()
                    .find(|(k, _)| k == key)
                    .is_none_or(|(_, h)| h != g)
            })
            .count();
        let counts_total = off.ref_counts.len();
        let counts_changed = off
            .ref_counts
            .iter()
            .filter(|(k, c)| on.ref_counts.get(*k).is_none_or(|d| d.count != c.count))
            .count();
        worst_vol = worst_vol.max(vol);
        tot[0] += booleans;
        tot[1] += f0;
        tot[2] += f1;
        tot[3] += changed;
        tot[4] += off.bodies.iter().filter(|b| b.shape.is_some()).count();
        tot[6] += refs_changed;
        tot[7] += refs_total;
        tot[8] += counts_changed;
        counts_sum += counts_total;
        let counts = format!("{counts_changed} / {counts_total}");
        println!(
            "| {name} | {booleans} | {f0} → {f1} | {changed} / {} | {refs_changed} / {refs_total} | {counts} | 0 | {vol:.3} |",
            off.bodies.iter().filter(|b| b.shape.is_some()).count()
        );
    }
    println!(
        "| **all** | {} | {} → {} | {} / {} | {} / {} | {} / {} | {} | {:.3} |",
        tot[0],
        tot[1],
        tot[2],
        tot[3],
        tot[4],
        tot[6],
        tot[7],
        tot[8],
        counts_sum,
        tot[5],
        worst_vol
    );
}
