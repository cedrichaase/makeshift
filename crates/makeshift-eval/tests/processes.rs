//! The phase 4 processes in the evaluator (spec §16.8): `resin`,
//! `cnc_router`, `sls` / `mjf` and `service` targets, their labels and
//! values, `make … finish:`, the errors, and the router's corner remedy.

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate, remedy};
use makeshift_kernel::OcctKernel;
use makeshift_make::{CheckOutcome, Derivation};

fn run(src: &str) -> Result<Outcome, Vec<Diagnostic>> {
    let mut k = OcctKernel::new();
    evaluate(&mut k, src, &Options::default()).map_err(|f| f.diagnostics)
}

fn ok(src: &str) -> Outcome {
    run(src).unwrap_or_else(|d| panic!("{d:#?}"))
}

fn error(src: &str) -> String {
    match run(src) {
        Ok(_) => panic!("expected an error"),
        Err(d) => {
            let e: Vec<_> = d.into_iter().filter(|d| d.is_error()).collect();
            assert_eq!(e.len(), 1, "{e:#?}");
            e[0].message.clone()
        }
    }
}

fn derivation(o: &Outcome, body: &str) -> Derivation {
    o.intent
        .bodies
        .iter()
        .find(|b| b.body == body)
        .and_then(|b| b.derivation.clone())
        .unwrap()
}

/// A 30 × 20 × `h` block made with `target`.
fn part(target: &str, h: f64, make: &str) -> String {
    format!(
        "makeshift 0.1\n\nt = {target}\n\nbody b\n  box size: (30, 20, {h})\n\nmake b with: t{make}\n"
    )
}

fn setting<'d>(d: &'d Derivation, name: &str) -> &'d str {
    &d.settings.iter().find(|s| s.name == name).unwrap().value
}

fn check(d: &Derivation, rule: &str) -> CheckOutcome {
    d.checks.iter().find(|c| c.rule == rule).unwrap().outcome
}

#[test]
fn resin_targets_take_labels_and_profiles() {
    let o = ok(&part(
        "resin layer: 0.025 materials: [resin_tough]",
        5.0,
        "",
    ));
    let d = &derivation(&o, "b");
    assert_eq!(d.process, "resin");
    assert_eq!(d.material.as_ref().unwrap().value, "tough resin (ABS-like)");
    assert_eq!(setting(d, "layer"), "0.025mm");
    assert_eq!(check(d, "resin/min_wall"), CheckOutcome::Pass);
    let o = ok(&part(
        "resin via: \"anycubic/photon-mono-m7-pro\"",
        5.0,
        " material: resin_flexible",
    ));
    let d = &derivation(&o, "b");
    assert!(
        d.source.contains("Anycubic Photon Mono M7 Pro"),
        "{}",
        d.source
    );
    assert_eq!(check(d, "resin/bed"), CheckOutcome::Pass);
    // values read like any target's
    ok("makeshift 0.1\n\nt = resin\n\nbody b\n  box size: (10, 10, t.drain_d + t.min_wall)\n");
    assert!(error(&part("resin nozzle: 0.4", 5.0, "")).contains("nozzle"));
    assert!(
        error(&part("resin materials: [pla]", 5.0, "")).contains("pla"),
        "an FDM material is no resin"
    );
}

#[test]
fn resin_finds_closed_voids() {
    // a cavity with material all around: a box with a smaller one taken out
    let src = "makeshift 0.1\n\nt = resin\n\nbody core\n  box size: (10, 10, 10) at: (0, 0, 5)\n\nbody b\n  box size: (20, 20, 20)\n  subtract core\n\nmake b with: t\n";
    let d = &derivation(&ok(src), "b");
    assert_eq!(check(d, "resin/drain"), CheckOutcome::Fail);
}

#[test]
fn routers_mill_plates_from_the_top() {
    let src = "makeshift 0.1\n\nr = cnc_router stock: plywood_12mm\n\nbody b\n  p = box size: (80, 60, 12)\n  sketch s on: p.top\n    rect size: (30, 20) round: r.tool_r\n  cut s depth: 5\n\nmake b with: r\n";
    let d = &derivation(&ok(src), "b");
    assert_eq!(d.process, "cnc_router");
    assert_eq!(d.material.as_ref().unwrap().value, "birch plywood 12mm");
    for rule in [
        "cnc_router/2.5d",
        "cnc_router/thickness",
        "cnc_router/depth",
        "cnc_router/corner",
    ] {
        assert_eq!(
            check(d, rule),
            CheckOutcome::Pass,
            "{rule}: {:#?}",
            d.checks
        );
    }
    assert!(
        setting(d, "depths").contains("5mm"),
        "{}",
        setting(d, "depths")
    );
    // a sharp pocket corner can't be milled
    let sharp = src.replace(" round: r.tool_r", "");
    let d = &derivation(&ok(&sharp), "b");
    assert_eq!(check(d, "cnc_router/corner"), CheckOutcome::Fail);
    assert!(error(&part("cnc_router tool: -3", 12.0, "")).contains("tool"));
}

#[test]
fn the_corner_remedy_fillets_every_sharp_corner() {
    let src = "makeshift 0.1\n\nr = cnc_router stock: plywood_12mm\n\nbody b\n  p = box size: (80, 60, 12)\n  sketch s on: p.top\n    rect size: (30, 20)\n  cut s depth: 5\n\nmake b with: r\n";
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, src, &Options::default()).unwrap();
    let r = rs
        .iter()
        .find(|r| r.rule == "cnc_router/corner")
        .unwrap_or_else(|| panic!("{rs:#?}"));
    assert!(r.geometry);
    let fixed = remedy::apply(src, r);
    assert!(fixed.contains("r: r.tool_r for: r"), "{fixed}");
    let d = &derivation(&ok(&fixed), "b");
    assert_eq!(check(d, "cnc_router/corner"), CheckOutcome::Pass);
}

#[test]
fn powder_processes() {
    for p in ["sls", "mjf"] {
        let o = ok(&part(p, 5.0, ""));
        let d = &derivation(&o, "b");
        assert_eq!(d.process, p);
        assert_eq!(d.material.as_ref().unwrap().value, "PA12 (nylon 12)");
        assert_eq!(check(d, &format!("{p}/escape")), CheckOutcome::Pass);
    }
}

#[test]
fn services_wrap_a_process() {
    let o = ok(&part(
        "service via: \"generic/sls-pa12\"",
        5.0,
        " finish: dyed_black",
    ));
    let d = &derivation(&o, "b");
    assert_eq!(d.process, "sls");
    assert!(
        d.source.starts_with("service generic/sls-pa12"),
        "{}",
        d.source
    );
    assert_eq!(setting(d, "finish"), "dyed_black");
    // the profile decides the process: `t.process` is sls
    ok("makeshift 0.1\n\nt = service via: \"generic/sls-pa12\"\nassert t.process == sls\n");
    let d = &derivation(
        &ok(&part(
            "service via: \"generic/sheet-metal\" stock: al5052_3_2mm",
            3.2,
            "",
        )),
        "b",
    );
    assert_eq!(d.process, "laser");
    assert!(
        setting(d, "kerf").starts_with("0mm"),
        "{}",
        setting(d, "kerf")
    );
}

#[test]
fn service_errors() {
    assert!(
        error(&part("service", 5.0, "")).contains("takes a service profile"),
        "no via:"
    );
    assert!(
        error(&part("service via: \"creality/k1\"", 5.0, "")).contains("is a machine"),
        "a machine profile"
    );
    assert!(
        error(&part("sls via: \"generic/sls-pa12\"", 5.0, "")).contains("is a service"),
        "a service profile on a process command"
    );
    assert!(
        error(&part(
            "service via: \"generic/sls-pa12\"",
            5.0,
            " finish: chrome"
        ))
        .contains("no finish `chrome`")
    );
    assert!(
        error(&part("fdm", 5.0, " finish: raw")).contains("doesn't apply to a fdm target"),
        "finishes are a service's"
    );
    assert!(
        error(&part(
            "service via: \"generic/sls-pa12\" stock: plywood_6mm",
            5.0,
            ""
        ))
        .contains("takes `materials:`")
    );
}
