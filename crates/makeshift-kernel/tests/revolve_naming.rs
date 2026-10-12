//! Revolve names every profile segment's face, including planar faces swept
//! by segments perpendicular to the axis (regression: they were unnamed).

use makeshift_kernel::*;

fn line(a: Vec2, b: Vec2, tag: &str) -> Seg {
    Seg::Line {
        a,
        b,
        tag: tag.into(),
    }
}

fn region(segs: Vec<Seg>) -> Region {
    Region {
        loops: vec![RegionLoop::Path(segs)],
        program: vec![RegionOp::Loop(0)],
    }
}

/// A washer section: radial segments `bottom`/`top` sweep planar annuli.
#[test]
fn revolve_names_planar_faces() {
    let mut k = OcctKernel::new();
    let r = region(vec![
        line([2.0, 0.0], [5.0, 0.0], "bottom"),
        line([5.0, 0.0], [5.0, 3.0], "outer"),
        line([5.0, 3.0], [2.0, 3.0], "top"),
        line([2.0, 3.0], [2.0, 0.0], "inner"),
    ]);
    let res = k
        .revolve_region(
            &Plane::XY,
            &r,
            [0.0, 0.0],
            [0.0, 1.0],
            std::f64::consts::TAU,
        )
        .unwrap();
    println!("{:?}", res.named);
    let infos = k.faces(res.shape).unwrap();
    for tag in ["bottom", "outer", "top", "inner"] {
        let f = res.named(tag).unwrap_or_else(|| panic!("no `{tag}`"));
        assert!(!f.is_empty(), "`{tag}` generated no face");
        for &i in f {
            let want_plane = tag == "bottom" || tag == "top";
            assert_eq!(
                infos[i as usize].surface == SurfaceKind::Plane,
                want_plane,
                "{tag}"
            );
        }
    }
}

/// A disc touching the axis: its cap is a full disc, the axis segment
/// generates nothing.
#[test]
fn revolve_names_disc_on_the_axis() {
    let mut k = OcctKernel::new();
    let r = region(vec![
        line([0.0, 0.0], [4.0, 0.0], "cap"),
        line([4.0, 0.0], [4.0, 6.0], "wall"),
        line([4.0, 6.0], [0.0, 6.0], "floor"),
        line([0.0, 6.0], [0.0, 0.0], "axis"),
    ]);
    let res = k
        .revolve_region(
            &Plane::XY,
            &r,
            [0.0, 0.0],
            [0.0, 1.0],
            std::f64::consts::TAU,
        )
        .unwrap();
    println!("{:?}", res.named);
    for tag in ["cap", "wall", "floor"] {
        let f = res.named(tag).unwrap_or_else(|| panic!("no `{tag}`"));
        assert_eq!(f.len(), 1, "`{tag}`: {f:?}");
    }
}
