//! Machine profiles (spec §16.7): `via:` lookup and precedence, the
//! bundled Creality K1, profile materials and stock, custom values, the
//! errors, and `make --pin`.

use std::path::{Path, PathBuf};

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate};
use makeshift_kernel::OcctKernel;
use makeshift_make::Derivation;

/// A fresh directory with `profiles/<id>.toml` files.
fn project(name: &str, profiles: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("profiles-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    for (id, src) in profiles {
        let p = dir.join("profiles").join(format!("{id}.toml"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_in(dir: Option<&Path>, user: Option<&Path>, src: &str) -> Result<Outcome, Vec<Diagnostic>> {
    let mut k = OcctKernel::new();
    let o = Options {
        base_dir: dir.map(Path::to_path_buf),
        profile_dir: user.map(Path::to_path_buf),
        ..Default::default()
    };
    evaluate(&mut k, src, &o).map_err(|f| f.diagnostics)
}

fn ok_in(dir: Option<&Path>, src: &str) -> Outcome {
    run_in(dir, None, src).unwrap_or_else(|d| panic!("{d:#?}"))
}

fn error_in(dir: Option<&Path>, src: &str) -> String {
    match run_in(dir, None, src) {
        Ok(_) => panic!("expected an error"),
        Err(d) => {
            let e: Vec<_> = d.into_iter().filter(|d| d.is_error()).collect();
            assert_eq!(e.len(), 1, "{e:#?}");
            e[0].message.clone()
        }
    }
}

fn derivation<'o>(o: &'o Outcome, body: &str) -> &'o Derivation {
    o.intent
        .bodies
        .iter()
        .find(|b| b.body == body)
        .and_then(|b| b.derivation.as_ref())
        .unwrap()
}

fn part(target: &str, body: &str, make: &str) -> String {
    format!(
        "makeshift 0.1\n\nprinter = {target}\n\nbody b\n{body}  box size: (30, 20, 5)\n\nmake b with: printer{make}\n"
    )
}

const SPACE: &str = r#"
[profile]
name = "Bay 3"
kind = "machine"
process = "fdm"
order_sheet = true

[machine]
bed = [100, 100, 100]
enclosure = true

[values]
snap_clearance = 0.3
max_overhang = "50deg"

[[material]]
id = "petg"
spool = "grey"
price = "20EUR/kg"
override = { temp_max = "90degC" }

[[material]]
id = "pla_cf"
base = "pla"
override = { name = "PLA-CF", needs = ["hardened_nozzle"] }
"#;

#[test]
fn the_bundled_k1() {
    let o = ok_in(None, &part("fdm via: \"creality/k1\"", "", ""));
    let d = derivation(&o, "b");
    assert!(
        d.source
            .starts_with("profile creality/k1: Creality K1, bundled, "),
        "{}",
        d.source
    );
    assert_eq!(d.material.as_ref().unwrap().value, "PLA");
    assert!(
        d.checks
            .iter()
            .any(|c| c.title == "fits the bed 220 × 220 × 250mm")
    );
    assert!(
        d.reasons
            .iter()
            .any(|r| r.contains("PLA, PETG, ABS, ASA and TPU 95A")),
        "{:?}",
        d.reasons
    );
    // the K1 is enclosed, so ABS passes where an open printer can't print
    // it (the profile lists ABS before ASA)
    let hot = "  temperature max: 80degC\n";
    let o = ok_in(None, &part("fdm via: \"creality/k1\"", hot, ""));
    assert_eq!(derivation(&o, "b").material.as_ref().unwrap().value, "ABS");
    let o = ok_in(None, &part("fdm", hot, ""));
    assert!(derivation(&o, "b").material.is_none());
    // slicer presets ride along
    let o = ok_in(None, &part("fdm via: \"creality/k1\"", "", ""));
    assert_eq!(
        derivation(&o, "b").slicer_filament.as_deref(),
        Some("Generic PLA @Creality")
    );
}

#[test]
fn labels_win_over_the_profile() {
    let src = "makeshift 0.1\n\nprinter = fdm via: \"creality/k1\" nozzle: 0.6 bed: (300, 300, 300)\nw = printer.min_wall\n";
    let o = ok_in(None, src);
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    let src = part(
        "fdm via: \"creality/k1\" nozzle: 0.6 materials: [petg]",
        "",
        "",
    );
    let o = ok_in(None, &src);
    let d = derivation(&o, "b");
    assert_eq!(d.material.as_ref().unwrap().value, "PETG");
    assert!(
        d.checks.iter().any(|c| c.title == "min wall ≥ 1.8mm"),
        "{:?}",
        d.checks
    );
    let e = error_in(
        None,
        &part("fdm via: \"creality/k1\" materials: [pa]", "", ""),
    );
    assert!(
        e.contains("the profile creality/k1 doesn't list `pa`"),
        "{e}"
    );
}

#[test]
fn a_project_profile_wins_and_carries_its_own_values() {
    let dir = project("space", &[("space/k1", SPACE), ("creality/k1", SPACE)]);
    let src = part(
        "fdm via: \"creality/k1\"",
        "  temperature max: 85degC\n  quantity 2\n",
        "",
    );
    let o = ok_in(Some(&dir), &src);
    let d = derivation(&o, "b");
    assert!(
        d.source.contains("Bay 3, profiles/creality/k1.toml"),
        "{}",
        d.source
    );
    // the profile's PETG datasheet allows 90degC; PLA-CF needs a hardened nozzle
    assert_eq!(d.material.as_ref().unwrap().value, "PETG");
    assert!(
        d.reasons
            .iter()
            .any(|r| r.contains("no hardened nozzle: excludes PLA-CF")),
        "{:?}",
        d.reasons
    );
    assert!(
        d.details.iter().any(|l| l == "spool: grey"),
        "{:?}",
        d.details
    );
    assert!(
        d.details.iter().any(|l| l.contains("for 2")),
        "{:?}",
        d.details
    );
    assert!(
        d.checks
            .iter()
            .any(|c| c.title.starts_with("overhang ≤ 50deg"))
    );
    let src = "makeshift 0.1\n\nprinter = fdm via: \"space/k1\"\nc = printer.snap_clearance\nbody b\n  box size: (10, 10, 4 + c)\n";
    assert!(ok_in(Some(&dir), src).warnings.is_empty());
    let e = error_in(Some(&dir), &src.replace("snap_clearance", "snap_clearence"));
    assert!(
        e.contains("did you mean `snap_clearance`?") || e.contains("no value `snap_clearence`"),
        "{e}"
    );
}

#[test]
fn the_user_directory_comes_after_the_project() {
    let user = project("user", &[]);
    let dir = user.join("mine");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k1.toml"), SPACE).unwrap();
    let src = part("fdm via: \"mine/k1\"", "", "");
    let o = run_in(None, Some(&user), &src).unwrap_or_else(|d| panic!("{d:#?}"));
    let d = derivation(&o, "b");
    assert!(d.source.contains("your profiles"), "{}", d.source);
    let e = match run_in(None, None, &src) {
        Err(d) => d[0].message.clone(),
        Ok(_) => panic!("found without the user directory"),
    };
    assert_eq!(e, "no profile `mine/k1`");
}

#[test]
fn profile_errors_point_at_via() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "x/bad",
            "[profile]\nname = \"X\"\nkind = \"machine\"\nprocess = \"fdm\"\n[machine]\nnozle = 0.4\n",
            "machine.nozle: a fdm profile's [machine] has",
        ),
        (
            "x/laser",
            "[profile]\nname = \"X\"\nkind = \"machine\"\nprocess = \"laser\"\n",
            "is for laser, not fdm",
        ),
        (
            "x/svc",
            "[profile]\nname = \"X\"\nkind = \"service\"\nprocess = \"sls\"\n",
            "is a service: someone else makes the part, so write `service via: \"x/svc\"`",
        ),
        (
            "x/mat",
            "[profile]\nname = \"X\"\nkind = \"machine\"\nprocess = \"fdm\"\n[[material]]\nid = \"wood\"\n",
            "is not a bundled fdm material",
        ),
        (
            "x/val",
            "[profile]\nname = \"X\"\nkind = \"machine\"\nprocess = \"fdm\"\n[values]\nnozzle = 0.4\n",
            "values.nozzle",
        ),
    ];
    for (id, toml, msg) in cases {
        let dir = project(&id.replace('/', "-"), &[(id, toml)]);
        let e = error_in(Some(&dir), &part(&format!("fdm via: \"{id}\""), "", ""));
        assert!(e.contains(msg), "{id}: {e}");
    }
    let e = error_in(None, &part("fdm via: \"creality/k2\"", "", ""));
    assert_eq!(e, "no profile `creality/k2`");
    let e = error_in(None, &part("fdm via: \"../k1\"", "", ""));
    assert!(e.contains("is not a profile name"), "{e}");
    let e = error_in(None, &part("fdm via: 4", "", ""));
    assert!(e.contains("takes a profile name in quotes"), "{e}");
}

#[test]
fn laser_profiles_measure_their_stock() {
    let epilog = r#"
[profile]
name = "Epilog"
kind = "machine"
process = "laser"

[machine]
bed = [610, 305]

[[stock]]
id = "plywood_6mm"
thickness = 6.2
kerf = 0.18
sheet = [600, 300]
price = "4EUR/sheet"
settings = { power = 100, speed = 12, passes = 1 }
"#;
    let dir = project("epilog", &[("space/epilog", epilog)]);
    let src = "makeshift 0.1\n\ncutter = laser via: \"space/epilog\"\nt = cutter.thickness for: cutter\n\nbody p\n  box size: (40, 30, t)\n\nmake p with: cutter\n";
    let o = ok_in(Some(&dir), src);
    let d = derivation(&o, "p");
    assert_eq!(d.material.as_ref().unwrap().value, "birch plywood 6.2mm");
    let s: Vec<String> = d
        .settings
        .iter()
        .map(|c| format!("{} {}", c.name, c.value))
        .collect();
    assert_eq!(s, ["kerf 0.18mm", "cut passes 1, power 100, speed 12"]);
    assert_eq!(d.details, ["sheet 600 × 300mm, 4EUR/sheet"]);
    let e = error_in(
        Some(&dir),
        &src.replace(
            "via: \"space/epilog\"",
            "via: \"space/epilog\" stock: mdf_3mm",
        ),
    );
    assert!(
        e.contains("the profile space/epilog has no stock `mdf_3mm`"),
        "{e}"
    );
}

#[test]
fn pin_writes_the_derived_choices() {
    let mut k = OcctKernel::new();
    let src = part(
        "fdm via: \"creality/k1\"",
        "  load 20N duty: cyclic\n",
        " rotate: (0, 0, 90)",
    );
    let (text, pinned) = makeshift_eval::pin::pin(&mut k, &src, &Options::default()).unwrap();
    assert!(
        text.contains("make b with: printer material: tpu perimeters: 4 infill: 25 layer: 0.2mm rotate: (0, 0, 90)\n"),
        "{text}"
    );
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].line, 9);
    let (again, pinned) = makeshift_eval::pin::pin(&mut k, &text, &Options::default()).unwrap();
    assert_eq!(again, text);
    assert!(pinned.is_empty());
    // a file without `make` has nothing to pin
    let plain = "makeshift 0.1\n\nbody b\n  box size: (1, 1, 1)\n";
    assert!(
        makeshift_eval::pin::pin(&mut k, plain, &Options::default())
            .unwrap()
            .1
            .is_empty()
    );
}
