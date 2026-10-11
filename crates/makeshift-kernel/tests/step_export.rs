//! STEP export (spec §11): valid, named, deterministic.

use makeshift_kernel::*;

#[test]
fn step_is_deterministic_and_names_products() {
    let mut k = OcctKernel::new();
    let a = k.make_box([0.0; 3], [10.0, 20.0, 5.0]).unwrap().shape;
    let b = k
        .cylinder([30.0, 0.0, 0.0], [0.0, 0.0, 1.0], 4.0, 8.0)
        .unwrap()
        .shape;
    let parts = vec![("plate".to_string(), a), ("post".to_string(), b)];
    let one = k.write_step(&parts).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let two = k.write_step(&parts).unwrap();
    if one != two {
        let (a, b) = (String::from_utf8_lossy(&one), String::from_utf8_lossy(&two));
        let diff: Vec<_> = a
            .lines()
            .zip(b.lines())
            .filter(|(x, y)| x != y)
            .take(5)
            .collect();
        panic!("two writes differ: {diff:?}");
    }
    let text = String::from_utf8(one).unwrap();
    assert!(text.starts_with("ISO-10303-21;"), "{}", &text[..80]);
    assert!(
        text.contains("FILE_NAME('makeshift','1970-01-01T00:00:00'"),
        "{}",
        &text[..600]
    );
    assert!(text.contains("PRODUCT('plate'"));
    assert!(text.contains("PRODUCT('post'"));
    assert!(text.contains("MANIFOLD_SOLID_BREP"));
    assert!(text.contains("SI_UNIT(.MILLI.,.METRE.)"));
}

#[test]
fn revolve_faces_of_a_body() {
    let mut k = OcctKernel::new();
    let b = k.make_box([2.0, 0.0, 0.0], [3.0, 1.0, 4.0]).unwrap();
    let front = b.named("front").unwrap().to_vec();
    // the front face (y = 0) about the z axis: a ring of 3 × 4 section
    let r = k
        .revolve_faces(
            b.shape,
            &front,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            std::f64::consts::TAU,
        )
        .unwrap();
    let v = k.volume(r.shape).unwrap();
    let want = std::f64::consts::PI * (25.0 - 4.0) * 4.0;
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    // every boundary edge of the face names a face, incl. the planar ones
    let sides: Vec<_> = r
        .named
        .iter()
        .filter(|(t, _)| t.starts_with("edge"))
        .collect();
    assert_eq!(sides.len(), 4);
    assert!(sides.iter().all(|(_, f)| f.len() == 1), "{sides:?}");
    // partial: start and end caps
    let q = k
        .revolve_faces(
            b.shape,
            &front,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            std::f64::consts::FRAC_PI_2,
        )
        .unwrap();
    assert_eq!(q.named("start").map(|f| f.len()), Some(1));
    assert_eq!(q.named("end").map(|f| f.len()), Some(1));
    assert!((k.volume(q.shape).unwrap() - want / 4.0).abs() < 1e-6 * want);
}
