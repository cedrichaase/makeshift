//! Synthetic hand-drawn strokes: an intended shape, distorted the way a
//! hand distorts it (slightly off scale and angle, wobbly, corners
//! rounded, the end overshooting or short of the start), must come out
//! as that shape. Seeded, so the strokes are the same on every run.

use makeshift_freehand::{Options, P2, recognize};
use std::f64::consts::TAU;

struct Rng(u64);

impl Rng {
    /// Uniform in [-1, 1).
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

/// The point a fraction `t` along an outline (wrapping when closed).
fn along(pts: &[P2], closed: bool, t: f64) -> P2 {
    let n = pts.len();
    let segs = if closed { n } else { n - 1 };
    let lens: Vec<f64> = (0..segs)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            (b[0] - a[0]).hypot(b[1] - a[1])
        })
        .collect();
    let total: f64 = lens.iter().sum();
    let mut want = if closed {
        t.rem_euclid(1.0)
    } else {
        t.clamp(0.0, 1.0)
    } * total;
    for i in 0..segs {
        if want <= lens[i] || i == segs - 1 {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let f = (want / lens[i]).min(1.0);
            return [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
        }
        want -= lens[i];
    }
    unreachable!()
}

/// A stroke drawn by a hand along `outline`.
pub fn draw(outline: &[P2], closed: bool, seed: u64) -> Vec<P2> {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..5 {
        r.next();
    }
    let (lo, hi) = outline
        .iter()
        .fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        });
    let diag = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    // off scale, sheared and turned a little
    let (sx, sy) = (1.0 + 0.06 * r.next(), 1.0 + 0.06 * r.next());
    let shear = 0.05 * r.next();
    let rot = 3f64.to_radians() * r.next();
    let warp = |p: P2| {
        let (x, y) = ((p[0] - c[0]) * sx, (p[1] - c[1]) * sy);
        let x = x + shear * y;
        let (s, co) = rot.sin_cos();
        [c[0] + x * co - y * s, c[1] + x * s + y * co]
    };
    let start = if closed { r.next().abs() } else { 0.0 };
    // closed: the end lands between 4 % short of the start and 8 % past it
    let span = if closed { 1.02 + 0.06 * r.next() } else { 1.0 };
    let n: usize = 400;
    let raw: Vec<P2> = (0..=n)
        .map(|i| warp(along(outline, closed, start + span * i as f64 / n as f64)))
        .collect();
    // corners rounded: a moving average over ~3 % of the length
    let w = 6;
    let smooth: Vec<P2> = (0..=n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(w), (i + w).min(n));
            let k = (b - a + 1) as f64;
            let s = raw[a..=b]
                .iter()
                .fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
            [s[0] / k, s[1] / k]
        })
        .collect();
    // wobble across the stroke, and a little jitter
    let ph: Vec<f64> = (0..3).map(|_| r.next() * TAU).collect();
    let amp = 0.012 * diag;
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let (a, b) = (smooth[i.saturating_sub(1)], smooth[(i + 1).min(n)]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l = dx.hypot(dy).max(1e-9);
            let off = amp
                * ((3.0 * TAU * t + ph[0]).sin()
                    + 0.6 * (7.0 * TAU * t + ph[1]).sin()
                    + 0.3 * (13.0 * TAU * t + ph[2]).sin())
                / 1.9;
            let j = 0.002 * diag;
            [
                smooth[i][0] - dy / l * off + j * r.next(),
                smooth[i][1] + dx / l * off + j * r.next(),
            ]
        })
        .collect()
}

fn regular(n: usize, c: P2, r: f64, angle_deg: f64) -> Vec<P2> {
    (0..n)
        .map(|k| {
            let t = angle_deg.to_radians() + TAU * k as f64 / n as f64;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect()
}

fn rect(c: P2, w: f64, h: f64, deg: f64) -> Vec<P2> {
    let (s, co) = deg.to_radians().sin_cos();
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .iter()
        .map(|(a, b)| {
            let (x, y) = (a * w / 2.0, b * h / 2.0);
            [c[0] + x * co - y * s, c[1] + x * s + y * co]
        })
        .collect()
}

struct Case {
    name: &'static str,
    outline: Vec<P2>,
    closed: bool,
    want: &'static str,
}

fn case(name: &'static str, outline: Vec<P2>, closed: bool, want: &'static str) -> Case {
    Case {
        name,
        outline,
        closed,
        want,
    }
}

fn cases() -> Vec<Case> {
    vec![
        case(
            "circle",
            regular(96, [12.0, -5.0], 15.0, 0.0),
            true,
            "circle",
        ),
        case("rect", rect([0.0, 0.0], 40.0, 25.0, 0.0), true, "rect"),
        case(
            "tilted rect",
            rect([10.0, 10.0], 30.0, 15.0, 30.0),
            true,
            "rect",
        ),
        case("square", rect([0.0, 0.0], 30.0, 30.0, 0.0), true, "square"),
        case(
            "right triangle",
            vec![[0.0, 0.0], [40.0, 0.0], [0.0, 25.0]],
            true,
            "right-triangle",
        ),
        case(
            "equilateral triangle",
            regular(3, [0.0, 0.0], 20.0, 90.0),
            true,
            "equilateral-triangle",
        ),
        case(
            "obtuse triangle",
            vec![[0.0, 0.0], [60.0, 0.0], [-10.0, 25.0]],
            true,
            "triangle",
        ),
        case(
            "acute triangle",
            vec![[0.0, 0.0], [50.0, 0.0], [12.0, 32.0]],
            true,
            "triangle",
        ),
        case(
            "hexagon",
            regular(6, [0.0, 0.0], 17.32, 0.0),
            true,
            "regular-polygon",
        ),
        case(
            "pentagon",
            regular(5, [0.0, 0.0], 20.0, 90.0),
            true,
            "regular-polygon",
        ),
        case("line", vec![[0.0, 0.0], [50.0, 20.0]], false, "line"),
        case(
            "L",
            vec![[0.0, 0.0], [40.0, 0.0], [40.0, 25.0]],
            false,
            "lines",
        ),
        case(
            "zigzag",
            vec![[0.0, 0.0], [15.0, 20.0], [30.0, 0.0], [45.0, 20.0]],
            false,
            "lines",
        ),
        case(
            "house",
            vec![
                [0.0, 0.0],
                [30.0, 0.0],
                [30.0, 20.0],
                [15.0, 32.0],
                [0.0, 20.0],
            ],
            true,
            "polygon",
        ),
        case("blob", blob(), true, "freehand"),
    ]
}

/// A smooth, lopsided outline that is no shape the viewport writes.
fn blob() -> Vec<P2> {
    (0..120)
        .map(|i| {
            let t = TAU * i as f64 / 120.0;
            let r = 15.0 * (1.0 + 0.3 * (2.0 * t).sin() + 0.2 * (3.0 * t).cos());
            [r * t.cos(), r * t.sin()]
        })
        .collect()
}

const SEEDS: u64 = 40;

#[test]
fn hand_drawn_shapes_are_recognised() {
    let mut report = String::new();
    let mut failed = Vec::new();
    for case in cases() {
        let (mut first, mut listed) = (0, 0);
        let mut misses: Vec<String> = Vec::new();
        for seed in 1..=SEEDS {
            let stroke = draw(&case.outline, case.closed, seed);
            let got = recognize(&stroke, &Options { grid: 1.0 });
            if got.first().map(|c| c.kind) == Some(case.want) {
                first += 1;
            } else {
                let top: Vec<String> = got
                    .iter()
                    .take(3)
                    .map(|c| format!("{} {:.2}", c.kind, c.score))
                    .collect();
                misses.push(format!("seed {seed}: {}", top.join(", ")));
            }
            if got.iter().take(4).any(|c| c.kind == case.want) {
                listed += 1;
            }
        }
        report.push_str(&format!(
            "{:22} first {first:2}/{SEEDS}  in top 4 {listed:2}/{SEEDS}\n",
            case.name
        ));
        for m in misses.iter().take(3) {
            report.push_str(&format!("    {m}\n"));
        }
        // first for nearly every hand, and always offered
        if (first as f64) < 0.9 * SEEDS as f64 || listed < SEEDS {
            failed.push(case.name);
        }
    }
    println!("{report}");
    assert!(failed.is_empty(), "misrecognised: {failed:?}\n{report}");
}

/// Zoomed in on a small part (0.1 mm grid) or out on a big one (5 mm), a
/// shape is still that shape, with values rounded for its size.
#[test]
fn recognition_does_not_depend_on_scale() {
    for (scale, grid) in [(0.1, 0.1), (5.0, 5.0)] {
        for case in cases() {
            let outline: Vec<P2> = case
                .outline
                .iter()
                .map(|p| [p[0] * scale, p[1] * scale])
                .collect();
            for seed in 1..=8 {
                let got = recognize(&draw(&outline, case.closed, seed), &Options { grid });
                assert!(
                    got.iter().take(4).any(|c| c.kind == case.want),
                    "{} ×{scale}, seed {seed}: {:?}",
                    case.name,
                    got.iter().map(|c| &c.title).collect::<Vec<_>>()
                );
            }
        }
    }
    let small = rect([0.0, 0.0], 4.0, 2.5, 0.0);
    let got = recognize(&draw(&small, true, 1), &Options { grid: 0.1 });
    assert_eq!(got[0].title, "Rectangle 4 × 2.5");
}

#[test]
fn degenerate_strokes_give_nothing_or_a_line() {
    let o = Options::default();
    assert!(recognize(&[], &o).is_empty());
    assert!(recognize(&[[1.0, 1.0]], &o).is_empty());
    assert!(recognize(&[[1.0, 1.0], [1.0, 1.0], [1.0, 1.0]], &o).is_empty());
    assert!(recognize(&[[f64::NAN, 0.0], [1.0, 1.0]], &o).is_empty());
    let two = recognize(&[[0.0, 0.0], [10.0, 0.0]], &o);
    assert_eq!(two[0].kind, "line");
    // a scribble back and forth over the same place still gives something
    let scribble: Vec<P2> = (0..60)
        .map(|i| [if i % 2 == 0 { 0.0 } else { 10.0 }, i as f64 * 0.05])
        .collect();
    assert!(!recognize(&scribble, &o).is_empty());
}

/// Same stroke, same list, to the bit.
#[test]
fn recognition_is_deterministic() {
    let stroke = draw(&rect([3.0, 4.0], 40.0, 25.0, 12.0), true, 7);
    let a = recognize(&stroke, &Options::default());
    let b = recognize(&stroke, &Options::default());
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
}

/// `CASE="right triangle" SEED=19 cargo test -p makeshift-freehand --test
/// synthetic one_stroke -- --ignored --nocapture`: what one stroke gives.
#[test]
#[ignore]
fn one_stroke() {
    let name = std::env::var("CASE").expect("CASE");
    let seed: u64 = std::env::var("SEED").expect("SEED").parse().unwrap();
    let c = cases()
        .into_iter()
        .find(|c| c.name == name)
        .expect("no such case");
    let stroke = draw(&c.outline, c.closed, seed);
    println!("from {:?} to {:?}", stroke[0], stroke[stroke.len() - 1]);
    for k in recognize(&stroke, &Options { grid: 1.0 }) {
        println!("{:.3} {}  {:?}", k.score, k.title, k.shape);
        for s in k.statements("") {
            println!("        {s}");
        }
    }
}
