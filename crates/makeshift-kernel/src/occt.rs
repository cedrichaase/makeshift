//! OCCT implementation of [`Kernel`] over the C++ facade.

use crate::ffi::bridge as ffi;
use crate::*;
use cxx::UniquePtr;

/// OCCT-backed kernel. Owns all shapes; hands out [`ShapeId`]s.
///
/// Not `Send`/`Sync`: OCCT shapes share topology (TShapes) between results,
/// and meshing writes triangulations onto them.
pub struct OcctKernel {
    shapes: Vec<Option<UniquePtr<ffi::Shape>>>,
    /// Run BRepCheck_Analyzer on the result of every boolean/fillet/shell and
    /// turn an invalid result into an error. OCCT sometimes reports success
    /// for garbage (e.g. a fillet radius larger than the adjacent faces).
    pub validate: bool,
}

impl Default for OcctKernel {
    fn default() -> Self {
        OcctKernel {
            shapes: Vec::new(),
            validate: true,
        }
    }
}

fn v3(a: Vec3) -> ffi::V3 {
    ffi::V3 {
        x: a[0],
        y: a[1],
        z: a[2],
    }
}
fn a3(v: ffi::V3) -> Vec3 {
    [v.x, v.y, v.z]
}

fn err(op: &'static str) -> impl Fn(cxx::Exception) -> KernelError {
    move |e| KernelError {
        op,
        message: e.what().to_string(),
    }
}

fn named(n: Vec<ffi::NamedFaces>) -> Vec<(String, Vec<FaceIdx>)> {
    n.into_iter().map(|n| (n.tag, n.faces)).collect()
}

impl OcctKernel {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&self, s: ShapeId, op: &'static str) -> KResult<&ffi::Shape> {
        self.shapes
            .get(s.0 as usize)
            .and_then(|o| o.as_ref())
            .and_then(|p| p.as_ref())
            .ok_or(KernelError {
                op,
                message: format!("unknown or released shape {s:?}"),
            })
    }

    fn check(&self, op: &'static str, s: &UniquePtr<ffi::Shape>) -> KResult<()> {
        let sh = s.as_ref().expect("non-null shape");
        if self.validate && !ffi::is_valid(sh) {
            return Err(KernelError {
                op,
                message: format!("{op} produced an invalid solid (BRepCheck failed)"),
            });
        }
        Ok(())
    }

    fn insert(&mut self, s: UniquePtr<ffi::Shape>) -> ShapeId {
        self.shapes.push(Some(s));
        ShapeId((self.shapes.len() - 1) as u32)
    }

    fn history(&self, raw: Vec<ffi::SubHist>, inputs: &[ShapeId]) -> History {
        let mut h = History::default();
        for &input in inputs {
            let shape = self.get(input, "history").expect("input shape alive");
            let nf = ffi::face_count(shape) as usize;
            let ne = ffi::edge_count(shape) as usize;
            let blank = || SubShapeHistory {
                fate: Fate::Vanished,
                generated_faces: vec![],
                generated_edges: vec![],
            };
            h.operands.push(OperandHistory {
                input,
                faces: vec![blank(); nf],
                edges: vec![blank(); ne],
            });
        }
        for r in raw {
            let what = if r.kind == 0 { "face" } else { "edge" };
            if r.deleted && r.present >= 0 {
                h.diagnostics.push(format!(
                    "operand {} {what} {}: IsDeleted() but present unchanged in output",
                    r.operand, r.index
                ));
            }
            // Topology wins over IsDeleted(): a sub-shape that is still in the
            // output (same TShape + location) is kept.
            let fate = if r.deleted && r.present >= 0 && r.modified.is_empty() {
                Fate::Kept(r.present as u32)
            } else if r.deleted {
                Fate::Deleted
            } else if !r.modified.is_empty() {
                Fate::Modified(r.modified.clone())
            } else if r.kept >= 0 {
                Fate::Kept(r.kept as u32)
            } else {
                Fate::Vanished
            };
            if r.deleted && !r.modified.is_empty() {
                h.diagnostics.push(format!(
                    "operand {} {what} {}: IsDeleted but also Modified",
                    r.operand, r.index
                ));
            }
            if r.lost > 0 {
                h.diagnostics.push(format!(
                    "operand {} {what} {}: {} Modified() results not in output",
                    r.operand, r.index, r.lost
                ));
            }
            if r.self_modified {
                h.diagnostics.push(format!(
                    "operand {} {what} {}: Modified() contains itself",
                    r.operand, r.index
                ));
            }
            if matches!(fate, Fate::Vanished) {
                h.diagnostics.push(format!(
                    "operand {} {what} {}: not deleted, not modified, not in output",
                    r.operand, r.index
                ));
            }
            let op = &mut h.operands[r.operand as usize];
            let slot = if r.kind == 0 {
                &mut op.faces[r.index as usize]
            } else {
                &mut op.edges[r.index as usize]
            };
            *slot = SubShapeHistory {
                fate,
                generated_faces: r.gen_faces,
                generated_edges: r.gen_edges,
            };
        }
        h
    }
}

impl Kernel for OcctKernel {
    fn make_box(&mut self, origin: Vec3, size: Vec3) -> KResult<OpResult> {
        let mut n = Vec::new();
        let s = ffi::make_box(v3(origin), v3(size), &mut n).map_err(err("box"))?;
        Ok(OpResult {
            shape: self.insert(s),
            history: History::default(),
            named: named(n),
        })
    }

    fn cylinder(&mut self, base: Vec3, axis: Vec3, radius: f64, height: f64) -> KResult<OpResult> {
        let mut n = Vec::new();
        let s = ffi::make_cylinder(v3(base), v3(axis), radius, height, &mut n)
            .map_err(err("cylinder"))?;
        Ok(OpResult {
            shape: self.insert(s),
            history: History::default(),
            named: named(n),
        })
    }

    fn extrude(&mut self, plane: &Plane, profile: &Profile, distance: f64) -> KResult<OpResult> {
        let mut segs = Vec::new();
        for (lid, l) in profile.loops.iter().enumerate() {
            match l {
                ProfileLoop::Polyline { points, tags } => {
                    if points.len() != tags.len() {
                        return Err(KernelError {
                            op: "extrude",
                            message: "one tag per segment required".into(),
                        });
                    }
                    for i in 0..points.len() {
                        let (a, b) = (points[i], points[(i + 1) % points.len()]);
                        segs.push(ffi::ProfileSeg {
                            loop_id: lid as u32,
                            kind: 0,
                            x0: a[0],
                            y0: a[1],
                            x1: b[0],
                            y1: b[1],
                            tag: tags[i].clone(),
                        });
                    }
                }
                ProfileLoop::Circle {
                    center,
                    radius,
                    tag,
                } => segs.push(ffi::ProfileSeg {
                    loop_id: lid as u32,
                    kind: 1,
                    x0: center[0],
                    y0: center[1],
                    x1: *radius,
                    y1: 0.0,
                    tag: tag.clone(),
                }),
            }
        }
        let (mut n, mut notes) = (Vec::new(), Vec::new());
        let s = ffi::extrude(
            v3(plane.origin),
            v3(plane.normal),
            v3(plane.u_axis),
            &segs,
            distance,
            &mut n,
            &mut notes,
        )
        .map_err(err("extrude"))?;
        let history = History {
            operands: vec![],
            diagnostics: notes,
        };
        Ok(OpResult {
            shape: self.insert(s),
            history,
            named: named(n),
        })
    }

    fn boolean(&mut self, op: BoolOp, a: ShapeId, b: ShapeId) -> KResult<OpResult> {
        let code = match op {
            BoolOp::Fuse => 0,
            BoolOp::Cut => 1,
            BoolOp::Common => 2,
        };
        let mut raw = Vec::new();
        let s = ffi::boolean_op(
            code,
            self.get(a, "boolean")?,
            self.get(b, "boolean")?,
            &mut raw,
        )
        .map_err(err("boolean"))?;
        self.check("boolean", &s)?;
        let history = self.history(raw, &[a, b]);
        Ok(OpResult {
            shape: self.insert(s),
            history,
            named: vec![],
        })
    }

    fn fillet(&mut self, s: ShapeId, edges: &[EdgeIdx], radius: f64) -> KResult<OpResult> {
        let mut raw = Vec::new();
        let out =
            ffi::fillet(self.get(s, "fillet")?, edges, radius, &mut raw).map_err(err("fillet"))?;
        self.check("fillet", &out)?;
        let history = self.history(raw, &[s]);
        // `.faces` of the fillet feature: everything generated from the filleted edges.
        let mut faces: Vec<FaceIdx> = edges
            .iter()
            .flat_map(|&e| {
                history.operands[0].edges[e as usize]
                    .generated_faces
                    .iter()
                    .copied()
            })
            .collect();
        faces.sort_unstable();
        faces.dedup();
        Ok(OpResult {
            shape: self.insert(out),
            history,
            named: vec![("faces".into(), faces)],
        })
    }

    fn shell(&mut self, s: ShapeId, open: &[FaceIdx], thickness: f64) -> KResult<OpResult> {
        let mut raw = Vec::new();
        let out =
            ffi::shell(self.get(s, "shell")?, open, thickness, &mut raw).map_err(err("shell"))?;
        self.check("shell", &out)?;
        let history = self.history(raw, &[s]);
        let mut inner: Vec<FaceIdx> = history.operands[0]
            .faces
            .iter()
            .flat_map(|f| f.generated_faces.iter().copied())
            .collect();
        inner.sort_unstable();
        inner.dedup();
        Ok(OpResult {
            shape: self.insert(out),
            history,
            named: vec![("inner".into(), inner)],
        })
    }

    fn faces(&self, s: ShapeId) -> KResult<Vec<FaceInfo>> {
        let sh = self.get(s, "faces")?;
        Ok(ffi::face_infos(sh)
            .into_iter()
            .map(|f| FaceInfo {
                surface: match f.surface {
                    0 => SurfaceKind::Plane,
                    1 => SurfaceKind::Cylinder,
                    2 => SurfaceKind::Cone,
                    3 => SurfaceKind::Sphere,
                    4 => SurfaceKind::Torus,
                    o => SurfaceKind::Other(o),
                },
                normal: a3(f.normal),
                centroid: a3(f.centroid),
                area: f.area,
                bbox: (a3(f.bb_min), a3(f.bb_max)),
            })
            .collect())
    }

    fn edges(&self, s: ShapeId) -> KResult<Vec<EdgeInfo>> {
        let sh = self.get(s, "edges")?;
        Ok(ffi::edge_infos(sh)
            .into_iter()
            .map(|e| EdgeInfo {
                curve: match e.curve {
                    -1 => CurveKind::Degenerate,
                    0 => CurveKind::Line,
                    1 => CurveKind::Circle,
                    o => CurveKind::Other(o),
                },
                p0: a3(e.p0),
                p1: a3(e.p1),
                mid: a3(e.mid),
                length: e.length,
            })
            .collect())
    }

    fn face_edges(&self, s: ShapeId, face: FaceIdx) -> KResult<Vec<EdgeIdx>> {
        ffi::face_edges(self.get(s, "face_edges")?, face).map_err(err("face_edges"))
    }

    fn solid_count(&self, s: ShapeId) -> KResult<u32> {
        Ok(ffi::solid_count(self.get(s, "solid_count")?))
    }

    fn volume(&self, s: ShapeId) -> KResult<f64> {
        Ok(ffi::volume(self.get(s, "volume")?))
    }

    fn is_valid(&self, s: ShapeId) -> KResult<bool> {
        Ok(ffi::is_valid(self.get(s, "is_valid")?))
    }

    fn mesh(&self, s: ShapeId, tolerance: f64) -> KResult<Mesh> {
        let mut out = ffi::MeshOut::default();
        ffi::tessellate(self.get(s, "mesh")?, tolerance, 0.35, &mut out).map_err(err("mesh"))?;
        Ok(Mesh::weld(
            &out.positions,
            &out.indices,
            &out.face_of_tri,
            1e-6,
        ))
    }

    fn release(&mut self, s: ShapeId) {
        if let Some(slot) = self.shapes.get_mut(s.0 as usize) {
            *slot = None;
        }
    }
}
