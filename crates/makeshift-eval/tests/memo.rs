//! The app's persistent kernel (`MemoKernel`, ADR 0002): re-evaluation
//! reuses unchanged work, and what it produces is exactly what a fresh
//! kernel produces.

use std::path::{Path, PathBuf};

use makeshift_eval::render::{self, MeshQuality};
use makeshift_eval::{Options, Outcome, evaluate};
use makeshift_kernel::export::write_3mf_objects;
use makeshift_kernel::{Cancel, Kernel, MemoKernel, MemoStats, OcctKernel};

fn example(name: &str) -> (PathBuf, String) {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let src = std::fs::read_to_string(&p).unwrap();
    (p, src)
}

fn memo() -> MemoKernel<OcctKernel> {
    let mut k = OcctKernel::new();
    k.set_keep_meshes(false);
    MemoKernel::new(k)
}

fn eval(k: &mut dyn Kernel, src: &str) -> Outcome {
    evaluate(
        k,
        src,
        &Options {
            overrides: Vec::new(),
        },
    )
    .unwrap_or_else(|f| panic!("{f}"))
}

/// The 3MF and STEP bytes of the outcome's single export file.
fn export(k: &mut dyn Kernel, path: &Path, outcome: &Outcome) -> (Vec<u8>, Vec<u8>) {
    let plan = render::plan(outcome, path, Some(Path::new("out.3mf")), None).unwrap();
    let [file] = &plan[..] else {
        panic!("one file")
    };
    let objs = render::meshes(k, outcome, file, MeshQuality::default()).unwrap();
    let objs: Vec<(&str, &makeshift_kernel::Mesh)> =
        objs.iter().map(|(n, m)| (n.as_str(), m)).collect();
    let mut mf = Vec::new();
    write_3mf_objects(&objs, &mut mf).unwrap();
    let step = render::step(k, outcome, file).unwrap();
    (mf, step)
}

fn fresh_export(path: &Path, src: &str) -> (Vec<u8>, Vec<u8>) {
    let mut k = OcctKernel::new();
    let o = eval(&mut k, src);
    export(&mut k, path, &o)
}

/// A viewport-style mesh of every body, as the app does after evaluating.
fn view(k: &dyn Kernel, o: &Outcome) {
    for b in &o.bodies {
        if let Some(s) = b.shape {
            k.mesh_with(s, 0.05, 0.25).unwrap();
        }
    }
}

#[test]
fn unchanged_reevaluation_does_no_kernel_work() {
    let (_, src) = example("13_gridfinity_baseplate.shift");
    let mut k = memo();
    eval(&mut k, &src);
    k.finish();
    let first = k.take_stats();
    assert!(first.misses > 50, "{first:?}");
    assert_eq!(first.hits, 0);

    let t = std::time::Instant::now();
    eval(&mut k, &src);
    let ms = t.elapsed().as_millis();
    k.finish();
    let second = k.take_stats();
    println!("first {first:?}, second {second:?} in {ms} ms");
    assert_eq!(
        second,
        MemoStats {
            hits: first.misses,
            misses: 0,
            evicted: 0
        }
    );
}

#[test]
fn editing_the_last_body_reuses_the_cells() {
    let (_, src) = example("13_gridfinity_baseplate.shift");
    let edited = src.replace("parallel(z) r: 4", "parallel(z) r: 3");
    assert_ne!(edited, src);
    let mut k = memo();
    eval(&mut k, &src);
    k.finish();
    let first = k.take_stats();
    let t = std::time::Instant::now();
    eval(&mut k, &edited);
    let ms = t.elapsed().as_millis();
    k.finish();
    let second = k.take_stats();
    println!("first {first:?}, after the edit {second:?} in {ms} ms");
    // the new fillet and the subtraction after it; the old two are evicted
    assert_eq!(second.misses, 2, "{second:?}");
    assert_eq!(second.hits, first.misses - 2);
    assert_eq!(second.evicted, 2);
}

#[test]
fn reused_results_export_the_same_bytes() {
    let (path, src) = example("13_gridfinity_baseplate.shift");
    let edited = src.replace("parallel(z) r: 4", "parallel(z) r: 3");
    let mut k = memo();
    for s in [&src, &edited, &src] {
        let o = eval(&mut k, s);
        view(&k, &o);
        k.finish();
    }
    // `src` again, rebuilt from cached cells and viewport-meshed shapes
    let o = eval(&mut k, &src);
    let reused = export(&mut k, &path, &o);
    let fresh = fresh_export(&path, &src);
    assert!(reused.0 == fresh.0, "3MF differs");
    assert!(reused.1 == fresh.1, "STEP differs");
}

#[test]
fn viewport_meshes_do_not_depend_on_the_cache() {
    let (_, src) = example("13_gridfinity_baseplate.shift");
    let mesh = |k: &dyn Kernel, o: &Outcome| {
        let s = o.bodies.iter().find(|b| b.name == "baseplate").unwrap();
        let m = k.mesh_with(s.shape.unwrap(), 0.05, 0.25).unwrap();
        (m.positions, m.triangles)
    };
    let edited = src.replace("parallel(z) r: 4", "parallel(z) r: 3");
    let mut fresh = memo();
    let o = eval(&mut fresh, &src);
    let t = std::time::Instant::now();
    let a = mesh(&fresh, &o);
    println!("viewport mesh in {} ms", t.elapsed().as_millis());
    let t = std::time::Instant::now();
    assert!(a == mesh(&fresh, &o));
    println!("again from the cache in {} ms", t.elapsed().as_millis());
    // `baseplate` rebuilt from cached, viewport-meshed `cells`
    let mut k = memo();
    for s in [&src, &edited] {
        let o = eval(&mut k, s);
        view(&k, &o);
        k.finish();
    }
    let o = eval(&mut k, &src);
    let b = mesh(&k, &o);
    assert!(
        a == b,
        "a shape built from meshed shapes meshes differently"
    );
}

#[test]
fn a_cancelled_evaluation_caches_nothing_wrong() {
    let (path, src) = example("13_gridfinity_baseplate.shift");
    let mut k = memo();
    let cancel = Cancel::new();
    k.inner_mut().set_cancel(cancel.clone());
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        c.cancel();
    });
    assert!(
        evaluate(
            &mut k,
            &src,
            &Options {
                overrides: Vec::new()
            }
        )
        .is_err()
    );
    // no `finish` after a cancelled evaluation
    let partial = k.take_stats();
    k.inner_mut().set_cancel(Cancel::new());
    let o = eval(&mut k, &src);
    let rest = k.take_stats();
    println!("cancelled run {partial:?}, then {rest:?}");
    assert!(rest.hits > 0 && rest.hits <= partial.misses, "{rest:?}");
    let reused = export(&mut k, &path, &o);
    assert!(reused == fresh_export(&path, &src));
}

/// Render times on a persistent kernel (evaluation, then viewport meshing):
/// `cargo test --release -p makeshift-eval --test memo -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_rerenders() {
    let (_, base) = example("13_gridfinity_baseplate.shift");
    for (x, y) in [(2, 2), (4, 3)] {
        let src = base
            .replace("units_x = 2", &format!("units_x = {x}"))
            .replace("units_y = 2", &format!("units_y = {y}"));
        let fillet = src.replace("parallel(z) r: 4", "parallel(z) r: 3");
        let cells = src.replace("magnet_d = 6.5mm", "magnet_d = 6.4mm");
        let mut k = memo();
        let steps = [
            ("fresh", &src),
            ("unchanged", &src),
            ("baseplate fillet edited", &fillet),
            ("fillet back", &src),
            ("magnet_d edited", &cells),
        ];
        for (what, s) in steps {
            let t = std::time::Instant::now();
            let o = eval(&mut k, s);
            let e = t.elapsed().as_millis();
            view(&k, &o);
            k.finish();
            let st = k.take_stats();
            println!(
                "{x}x{y} {what}: eval {e} ms, total {} ms ({} hits, {} misses, {} cached)",
                t.elapsed().as_millis(),
                st.hits,
                st.misses,
                k.len()
            );
        }
    }
}
