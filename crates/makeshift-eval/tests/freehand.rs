//! Freehand shapes end to end (ADR 0005): whatever `makeshift-freehand`
//! offers for a stroke is source that is formatted and evaluates, closed
//! shapes as material. The recognition itself is tested in its own crate.

use makeshift_eval::{Options, evaluate};
use makeshift_freehand::{Options as FreehandOptions, P2, recognize};
use makeshift_kernel::OcctKernel;
use std::f64::consts::TAU;

/// A stroke along `outline`, slightly wobbly.
fn stroke(outline: &[P2], closed: bool) -> Vec<P2> {
    let n = outline.len();
    let segs = if closed { n } else { n - 1 };
    let mut out = Vec::new();
    for i in 0..segs {
        let (a, b) = (outline[i], outline[(i + 1) % n]);
        for k in 0..40 {
            let t = k as f64 / 40.0;
            let w = 0.3 * (TAU * (i as f64 * 0.37 + t * 2.0)).sin();
            out.push([
                a[0] + (b[0] - a[0]) * t + w * 0.2,
                a[1] + (b[1] - a[1]) * t + w,
            ]);
        }
    }
    out.push(if closed { outline[0] } else { outline[n - 1] });
    out
}

fn regular(n: usize, r: f64, deg: f64) -> Vec<P2> {
    (0..n)
        .map(|k| {
            let t = deg.to_radians() + TAU * k as f64 / n as f64;
            [5.0 + r * t.cos(), -3.0 + r * t.sin()]
        })
        .collect()
}

#[test]
fn every_offered_shape_is_formatted_source_that_evaluates() {
    let cases: Vec<(Vec<P2>, bool)> = vec![
        (regular(64, 15.0, 0.0), true),
        (
            vec![[0.0, 0.0], [40.0, 0.0], [40.0, 25.0], [0.0, 25.0]],
            true,
        ),
        (regular(4, 20.0, 30.0), true),
        (vec![[0.0, 0.0], [40.0, 0.0], [0.0, 25.0]], true),
        (vec![[3.0, 2.0], [30.0, 18.0], [-12.0, 26.0]], true),
        (regular(3, 20.0, 90.0), true),
        (regular(6, 17.3, 0.0), true),
        (regular(5, 20.0, 90.0), true),
        (
            vec![
                [0.0, 0.0],
                [30.0, 0.0],
                [30.0, 20.0],
                [15.0, 32.0],
                [0.0, 20.0],
            ],
            true,
        ),
        (vec![[0.0, 0.0], [50.0, 20.0]], false),
        (vec![[0.0, 0.0], [40.0, 0.0], [40.0, 25.0]], false),
    ];
    let mut checked = 0;
    for (outline, closed) in cases {
        let found = recognize(&stroke(&outline, closed), &FreehandOptions::default());
        assert!(!found.is_empty(), "nothing for {outline:?}");
        for c in found {
            let (_, closed) = c.outline();
            let body = c
                .statements("")
                .iter()
                .map(|s| format!("  {s}\n"))
                .collect::<String>();
            let mut src = format!("makeshift 0.1\n\nsketch sketch1 on: xy\n{body}");
            if closed {
                src.push_str("\nbody body1\n  extrude sketch1 by: 5\n");
            }
            // canonical as written; a long polyline is wrapped by the
            // formatting every GUI edit gets (`format_touched`)
            let formatted = makeshift_fmt::format(&src).unwrap();
            if c.kind != "freehand" {
                assert_eq!(formatted, src, "{}: not formatted", c.title);
            }
            let src = formatted;
            let mut k = OcctKernel::new();
            let out = evaluate(&mut k, &src, &Options::default())
                .unwrap_or_else(|f| panic!("{}: {f}\n{src}", c.title));
            assert!(
                out.warnings.is_empty(),
                "{}: {:?}\n{src}",
                c.title,
                out.warnings
            );
            if closed {
                assert_eq!(out.bodies.len(), 1, "{}: no body\n{src}", c.title);
            }
            checked += 1;
        }
    }
    assert!(checked >= 30, "only {checked} shapes checked");
}

/// The right triangle keeps its right angle when a corner is dragged: its
/// lock is one the GUI recognises, and its free points are hints.
#[test]
fn the_right_triangle_is_locked_like_the_gui_locks_it() {
    let found = recognize(
        &stroke(&[[0.0, 0.0], [40.0, 0.0], [0.0, 25.0]], true),
        &FreehandOptions::default(),
    );
    let right = found.iter().find(|c| c.kind == "right-triangle").unwrap();
    let lines = right.statements("");
    assert_eq!(
        lines,
        vec![
            "l1 = line from: (0, 0) to: ~(40, 0)",
            "l2 = line from: l1.end to: ~(0, 25)",
            "l3 = line from: l2.end to: l1.start",
            "constrain perpendicular(l3, l1)",
        ]
    );
    // dragged: the hint moves, the solver keeps the corner square
    let src = "makeshift 0.1\n\nsketch sketch1 on: xy\n  l1 = line from: (0, 0) to: ~(40, 3)\n  l2 = line from: l1.end to: ~(0, 25)\n  l3 = line from: l2.end to: l1.start\n  constrain perpendicular(l3, l1)\n";
    let mut k = OcctKernel::new();
    let out = evaluate(&mut k, src, &Options::default()).unwrap_or_else(|f| panic!("{f}"));
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}
