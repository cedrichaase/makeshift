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
    /// With `validate`: also check the results of ops that rebuild a held
    /// shape ([`Kernel::set_check_rebuilds`]).
    check_rebuilds: bool,
    cancel: Cancel,
    /// Whether meshing leaves its triangulations on the shape
    /// ([`OcctKernel::set_keep_meshes`]).
    keep_meshes: bool,
    /// Face/edge queries per shape. Shapes never change once created, so
    /// the cache is always valid (evaluation queries the same shape often).
    face_cache: std::cell::RefCell<std::collections::HashMap<u32, Vec<FaceInfo>>>,
    /// The same by face, across shapes (see `ffi::FaceInfoCache`).
    face_info_cache: std::cell::RefCell<UniquePtr<ffi::FaceInfoCache>>,
    edge_cache: std::cell::RefCell<std::collections::HashMap<u32, Vec<EdgeInfo>>>,
}

impl Default for OcctKernel {
    fn default() -> Self {
        OcctKernel {
            shapes: Vec::new(),
            validate: true,
            check_rebuilds: true,
            cancel: Cancel::default(),
            keep_meshes: true,
            face_cache: Default::default(),
            face_info_cache: std::cell::RefCell::new(ffi::new_face_info_cache()),
            edge_cache: Default::default(),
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

fn region_ffi(r: &Region) -> (Vec<ffi::Seg2>, Vec<ffi::RegionOp>) {
    let mut segs = Vec::new();
    for (lid, l) in r.loops.iter().enumerate() {
        let loop_id = lid as u32;
        match l {
            RegionLoop::Circle {
                center,
                radius,
                tag,
            } => segs.push(ffi::Seg2 {
                loop_id,
                kind: 1,
                x0: center[0],
                y0: center[1],
                x1: *radius,
                y1: 0.0,
                xm: 0.0,
                ym: 0.0,
                xc: 0.0,
                yc: 0.0,
                tag: tag.clone(),
            }),
            RegionLoop::Path(p) => {
                for s in p {
                    segs.push(match s {
                        Seg::Line { a, b, tag } => ffi::Seg2 {
                            loop_id,
                            kind: 0,
                            x0: a[0],
                            y0: a[1],
                            x1: b[0],
                            y1: b[1],
                            xm: 0.0,
                            ym: 0.0,
                            xc: 0.0,
                            yc: 0.0,
                            tag: tag.clone(),
                        },
                        Seg::Arc { a, m, b, tag } => ffi::Seg2 {
                            loop_id,
                            kind: 2,
                            x0: a[0],
                            y0: a[1],
                            x1: b[0],
                            y1: b[1],
                            xm: m[0],
                            ym: m[1],
                            xc: 0.0,
                            yc: 0.0,
                            tag: tag.clone(),
                        },
                        Seg::Bezier { a, c1, c2, b, tag } => ffi::Seg2 {
                            loop_id,
                            kind: 3,
                            x0: a[0],
                            y0: a[1],
                            x1: b[0],
                            y1: b[1],
                            xm: c1[0],
                            ym: c1[1],
                            xc: c2[0],
                            yc: c2[1],
                            tag: tag.clone(),
                        },
                    })
                }
            }
        }
    }
    let program = r
        .program
        .iter()
        .map(|op| match *op {
            RegionOp::Loop(i) => ffi::RegionOp { op: 0, arg: i },
            RegionOp::Union => ffi::RegionOp { op: 1, arg: 0 },
            RegionOp::Difference => ffi::RegionOp { op: 2, arg: 0 },
            RegionOp::Intersection => ffi::RegionOp { op: 3, arg: 0 },
            RegionOp::Disjoint => ffi::RegionOp { op: 4, arg: 0 },
        })
        .collect();
    (segs, program)
}

fn named(n: Vec<ffi::NamedFaces>) -> Vec<(String, Vec<FaceIdx>)> {
    n.into_iter().map(|n| (n.tag, n.faces)).collect()
}

impl OcctKernel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Make `cancel` stop this kernel's work ([`Kernel::cancelled`]).
    pub fn set_cancel(&mut self, cancel: Cancel) {
        self.cancel = cancel;
    }

    /// Whether meshing leaves its triangulations on the shape (the default).
    /// OCCT stores them on shared topology, so they can change later
    /// results: a later mesh of a shape sharing those faces reuses them.
    /// Off, every mesh starts from scratch and the shape stays exactly as
    /// the op made it, which a kernel reused across evaluations needs
    /// ([`crate::MemoKernel`]).
    pub fn set_keep_meshes(&mut self, keep: bool) {
        self.keep_meshes = keep;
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

    /// [`Self::check`] for the result of an op on a held shape.
    fn check_rebuild(&self, op: &'static str, s: &UniquePtr<ffi::Shape>) -> KResult<()> {
        if self.check_rebuilds {
            self.check(op, s)
        } else {
            Ok(())
        }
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
            &self.cancel,
        )
        .map_err(err("boolean"))?;
        self.check_rebuild("boolean", &s)?;
        let history = self.history(raw, &[a, b]);
        Ok(OpResult {
            shape: self.insert(s),
            history,
            named: vec![],
        })
    }

    fn fillet(&mut self, s: ShapeId, edges: &[EdgeIdx], radius: f64) -> KResult<OpResult> {
        let mut raw = Vec::new();
        let out = ffi::fillet(
            self.get(s, "fillet")?,
            edges,
            radius,
            &mut raw,
            &self.cancel,
        )
        .map_err(err("fillet"))?;
        self.check_rebuild("fillet", &out)?;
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
        let out = ffi::shell(
            self.get(s, "shell")?,
            open,
            thickness,
            &mut raw,
            &self.cancel,
        )
        .map_err(err("shell"))?;
        self.check_rebuild("shell", &out)?;
        let history = self.history(raw, &[s]);
        let mut inner: Vec<FaceIdx> = if open.is_empty() {
            // a closed hollow: the cavity's faces are the ones no input
            // face became
            let n = ffi::face_count(&out) as FaceIdx;
            let mut from_input: Vec<FaceIdx> = history.operands[0]
                .faces
                .iter()
                .flat_map(|f| match &f.fate {
                    Fate::Kept(i) => vec![*i],
                    Fate::Modified(v) => v.clone(),
                    _ => Vec::new(),
                })
                .collect();
            from_input.sort_unstable();
            (0..n)
                .filter(|f| from_input.binary_search(f).is_err())
                .collect()
        } else {
            history.operands[0]
                .faces
                .iter()
                .flat_map(|f| f.generated_faces.iter().copied())
                .collect()
        };
        inner.sort_unstable();
        inner.dedup();
        Ok(OpResult {
            shape: self.insert(out),
            history,
            named: vec![("inner".into(), inner)],
        })
    }

    fn extrude_region(
        &mut self,
        plane: &Plane,
        region: &Region,
        distance: f64,
        draft: f64,
    ) -> KResult<OpResult> {
        let (segs, program) = region_ffi(region);
        let (mut n, mut notes) = (Vec::new(), Vec::new());
        let s = ffi::extrude_profile(
            v3(plane.origin),
            v3(plane.normal),
            v3(plane.u_axis),
            &segs,
            &program,
            distance,
            draft,
            &mut n,
            &mut notes,
        )
        .map_err(err("extrude"))?;
        self.check("extrude", &s)?;
        Ok(OpResult {
            shape: self.insert(s),
            history: History {
                operands: vec![],
                diagnostics: notes,
            },
            named: named(n),
        })
    }

    fn revolve_region(
        &mut self,
        plane: &Plane,
        region: &Region,
        axis_origin: Vec2,
        axis_dir: Vec2,
        angle: f64,
    ) -> KResult<OpResult> {
        let (segs, program) = region_ffi(region);
        let (mut n, mut notes) = (Vec::new(), Vec::new());
        let s = ffi::revolve_profile(
            v3(plane.origin),
            v3(plane.normal),
            v3(plane.u_axis),
            &segs,
            &program,
            v3([axis_origin[0], axis_origin[1], 0.0]),
            v3([axis_dir[0], axis_dir[1], 0.0]),
            angle,
            &mut n,
            &mut notes,
        )
        .map_err(err("revolve"))?;
        self.check("revolve", &s)?;
        Ok(OpResult {
            shape: self.insert(s),
            history: History {
                operands: vec![],
                diagnostics: notes,
            },
            named: named(n),
        })
    }

    fn extrude_faces(
        &mut self,
        s: ShapeId,
        faces: &[FaceIdx],
        distance: f64,
        draft: f64,
    ) -> KResult<OpResult> {
        let mut n = Vec::new();
        let out = ffi::extrude_faces(self.get(s, "extrude")?, faces, distance, draft, &mut n)
            .map_err(err("extrude"))?;
        self.check("extrude", &out)?;
        Ok(OpResult {
            shape: self.insert(out),
            history: History::default(),
            named: named(n),
        })
    }

    fn sphere(&mut self, center: Vec3, radius: f64) -> KResult<OpResult> {
        let mut n = Vec::new();
        let s = ffi::make_sphere(v3(center), radius, &mut n).map_err(err("sphere"))?;
        Ok(OpResult {
            shape: self.insert(s),
            history: History::default(),
            named: named(n),
        })
    }

    fn chamfer(&mut self, s: ShapeId, edges: &[EdgeIdx], distance: f64) -> KResult<OpResult> {
        let mut raw = Vec::new();
        let out = ffi::chamfer(
            self.get(s, "chamfer")?,
            edges,
            distance,
            &mut raw,
            &self.cancel,
        )
        .map_err(err("chamfer"))?;
        self.check_rebuild("chamfer", &out)?;
        let history = self.history(raw, &[s]);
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

    fn transform(&mut self, s: ShapeId, t: Transform) -> KResult<OpResult> {
        let (kind, a, b, angle) = match t {
            Transform::Translate(d) => (0, d, [0.0; 3], 0.0),
            Transform::Rotate {
                origin,
                axis,
                angle,
            } => (1, origin, axis, angle),
            Transform::Mirror { origin, normal } => (2, origin, normal, 0.0),
            Transform::Scale { origin, factors } => (3, origin, factors, 0.0),
        };
        let mut raw = Vec::new();
        let out = ffi::transform_shape(
            self.get(s, "transform")?,
            kind,
            v3(a),
            v3(b),
            angle,
            &mut raw,
        )
        .map_err(err("transform"))?;
        let history = self.history(raw, &[s]);
        Ok(OpResult {
            shape: self.insert(out),
            history,
            named: vec![],
        })
    }

    fn unify(&mut self, s: ShapeId) -> KResult<OpResult> {
        let mut raw = Vec::new();
        let out = ffi::unify(self.get(s, "unify")?, &mut raw).map_err(err("unify"))?;
        self.check_rebuild("unify", &out)?;
        let history = self.history(raw, &[s]);
        Ok(OpResult {
            shape: self.insert(out),
            history,
            named: vec![],
        })
    }

    fn bbox(&self, s: ShapeId) -> KResult<(Vec3, Vec3)> {
        let b = ffi::bbox(self.get(s, "bbox")?);
        Ok((a3(b.min), a3(b.max)))
    }

    fn compound(&mut self, parts: &[ShapeId]) -> KResult<OpResult> {
        let mut list = ffi::new_shape_list();
        for &p in parts {
            ffi::shape_list_push(list.pin_mut(), self.get(p, "compound")?);
        }
        let mut raw = Vec::new();
        let out = ffi::make_compound(&list, &mut raw).map_err(err("compound"))?;
        let history = self.history(raw, parts);
        Ok(OpResult {
            shape: self.insert(out),
            history,
            named: vec![],
        })
    }

    fn mesh_with(&self, s: ShapeId, linear: f64, angular: f64) -> KResult<Mesh> {
        let mut out = ffi::MeshOut::default();
        ffi::tessellate(
            self.get(s, "mesh")?,
            linear,
            angular,
            self.keep_meshes,
            &mut out,
        )
        .map_err(err("mesh"))?;
        Ok(Mesh::weld(
            &out.positions,
            &out.indices,
            &out.face_of_tri,
            1e-6,
        ))
    }

    fn faces(&self, s: ShapeId) -> KResult<Vec<FaceInfo>> {
        if let Some(v) = self.face_cache.borrow().get(&s.0) {
            return Ok(v.clone());
        }
        let sh = self.get(s, "faces")?;
        let v: Vec<FaceInfo> = ffi::face_infos(sh, self.face_info_cache.borrow_mut().pin_mut())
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
            .collect();
        self.face_cache.borrow_mut().insert(s.0, v.clone());
        Ok(v)
    }

    fn edges(&self, s: ShapeId) -> KResult<Vec<EdgeInfo>> {
        if let Some(v) = self.edge_cache.borrow().get(&s.0) {
            return Ok(v.clone());
        }
        let sh = self.get(s, "edges")?;
        let v: Vec<EdgeInfo> = ffi::edge_infos(sh)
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
            .collect();
        self.edge_cache.borrow_mut().insert(s.0, v.clone());
        Ok(v)
    }

    fn face_edges(&self, s: ShapeId, face: FaceIdx) -> KResult<Vec<EdgeIdx>> {
        ffi::face_edges(self.get(s, "face_edges")?, face).map_err(err("face_edges"))
    }

    fn edge_polylines(&self, s: ShapeId, linear: f64, angular: f64) -> KResult<Vec<Vec<Vec3>>> {
        let mut out = ffi::EdgePolylines::default();
        ffi::edge_polylines(self.get(s, "edge_polylines")?, linear, angular, &mut out)
            .map_err(err("edge_polylines"))?;
        Ok(out
            .offsets
            .windows(2)
            .map(|w| {
                out.points[3 * w[0] as usize..3 * w[1] as usize]
                    .as_chunks::<3>()
                    .0
                    .to_vec()
            })
            .collect())
    }

    fn face_distances(&self, s: ShapeId, faces: &[FaceIdx], p: Vec3) -> KResult<Vec<f64>> {
        ffi::face_distances(self.get(s, "face_distances")?, faces, v3(p))
            .map_err(err("face_distances"))
    }

    fn solid_count(&self, s: ShapeId) -> KResult<u32> {
        Ok(ffi::solid_count(self.get(s, "solid_count")?))
    }

    fn shell_count(&self, s: ShapeId) -> KResult<u32> {
        Ok(ffi::shell_count(self.get(s, "shell_count")?))
    }

    fn volume(&self, s: ShapeId) -> KResult<f64> {
        Ok(ffi::volume(self.get(s, "volume")?))
    }

    fn surface_area(&self, s: ShapeId) -> KResult<f64> {
        Ok(ffi::surface_area(self.get(s, "surface_area")?))
    }

    fn is_valid(&self, s: ShapeId) -> KResult<bool> {
        Ok(ffi::is_valid(self.get(s, "is_valid")?))
    }

    fn set_check_rebuilds(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.check_rebuilds, on)
    }

    fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    fn mesh(&self, s: ShapeId, tolerance: f64) -> KResult<Mesh> {
        let mut out = ffi::MeshOut::default();
        ffi::tessellate(
            self.get(s, "mesh")?,
            tolerance,
            0.35,
            self.keep_meshes,
            &mut out,
        )
        .map_err(err("mesh"))?;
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
        self.face_cache.borrow_mut().remove(&s.0);
        self.edge_cache.borrow_mut().remove(&s.0);
    }

    fn compact(&mut self) {
        // per-face entries can't tell which shapes still use them
        *self.face_info_cache.borrow_mut() = ffi::new_face_info_cache();
    }

    fn revolve_faces(
        &mut self,
        s: ShapeId,
        faces: &[FaceIdx],
        axis_origin: Vec3,
        axis_dir: Vec3,
        angle: f64,
    ) -> KResult<OpResult> {
        let mut n = Vec::new();
        let out = ffi::revolve_faces(
            self.get(s, "revolve")?,
            faces,
            v3(axis_origin),
            v3(axis_dir),
            angle,
            &mut n,
        )
        .map_err(err("revolve"))?;
        self.check("revolve", &out)?;
        Ok(OpResult {
            shape: self.insert(out),
            history: History::default(),
            named: named(n),
        })
    }

    fn write_step(&self, parts: &[(String, ShapeId)]) -> KResult<Vec<u8>> {
        let mut list = ffi::new_shape_list();
        for (_, p) in parts {
            ffi::shape_list_push(list.pin_mut(), self.get(*p, "step")?);
        }
        let names: Vec<String> = parts.iter().map(|(n, _)| n.clone()).collect();
        ffi::write_step(&list, &names).map_err(err("step"))
    }

    fn read_step(&mut self, bytes: &[u8]) -> KResult<StepImport> {
        const OP: &str = "read_step";
        if bytes.len() > STEP_SIZE_LIMIT {
            return Err(KernelError {
                op: OP,
                message: format!(
                    "STEP file too large: {} bytes (limit {} MB)",
                    bytes.len(),
                    STEP_SIZE_LIMIT >> 20
                ),
            });
        }
        let cancelled = || KernelError {
            op: OP,
            message: "cancelled".into(),
        };
        if self.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let mut header = crate::step::parse_header(bytes);
        let mut info = ffi::StepReadInfo::default();
        let mut shapes = ffi::read_step(bytes, &self.cancel, &mut info).map_err(err(OP))?;
        header.units = info
            .units
            .split(',')
            .filter(|u| !u.is_empty())
            .map(crate::step::unit_name)
            .collect::<Vec<_>>()
            .join(",");
        let mut warnings = info.warnings;
        let n = ffi::shape_vec_len(&shapes) as usize;
        let mut solids: Vec<ImportedSolid> = Vec::with_capacity(n);
        for i in 0..n {
            if self.cancel.is_cancelled() {
                for s in std::mem::take(&mut solids) {
                    self.release(s.result.shape);
                }
                return Err(cancelled());
            }
            let sh = ffi::shape_vec_take(shapes.pin_mut(), i as u32).map_err(err(OP))?;
            if !ffi::is_valid(&sh) {
                warnings.push(format!("solid {} is not valid (BRepCheck failed)", i + 1));
            }
            let product = info
                .has_product
                .get(i)
                .copied()
                .unwrap_or(false)
                .then(|| info.products.get(i).cloned())
                .flatten();
            solids.push(ImportedSolid {
                result: OpResult {
                    shape: self.insert(sh),
                    history: History::default(),
                    named: vec![],
                },
                product,
                placed: info.placed.get(i).copied().unwrap_or(false),
            });
        }
        if solids.is_empty() {
            return Err(KernelError {
                op: OP,
                message: match warnings.first() {
                    Some(w) => format!("STEP import: the file has no solids ({w})"),
                    None => "STEP import: the file has no solids".into(),
                },
            });
        }
        Ok(StepImport {
            solids,
            header,
            warnings,
        })
    }

    fn surfaces(&self, s: ShapeId) -> KResult<Vec<Surface>> {
        let raw = ffi::surfaces(self.get(s, "surfaces")?).map_err(err("surfaces"))?;
        Ok(raw.into_iter().map(surface).collect())
    }

    fn curves(&self, s: ShapeId) -> KResult<Vec<Curve>> {
        let raw = ffi::curves(self.get(s, "curves")?).map_err(err("curves"))?;
        Ok(raw
            .into_iter()
            .map(|c| match c.kind {
                0 => Curve::Line {
                    p0: nz(a3(c.p0)),
                    p1: nz(a3(c.p1)),
                },
                1 => Curve::Circle {
                    center: nz(a3(c.center)),
                    axis: nz(unit(a3(c.axis))),
                    radius: c.radius,
                    sweep: c.sweep,
                },
                k => Curve::Other { kind: k },
            })
            .collect())
    }

    fn section(&self, s: ShapeId, plane: &Plane) -> KResult<Vec<Vec<Seg>>> {
        let n = unit(plane.normal);
        let u0 = plane.u_axis;
        let u = unit(sub(u0, scale(n, dot(n, u0))));
        if dot(n, n) < 0.5 || dot(u, u) < 0.5 {
            return Err(KernelError {
                op: "section",
                message: "section: the plane's normal and u axis must be independent".into(),
            });
        }
        let v = cross(n, u);
        let mut out = ffi::SectionOut::default();
        ffi::section(self.get(s, "section")?, v3(plane.origin), v3(n), &mut out)
            .map_err(err("section"))?;
        let to2 = |p: ffi::V3| {
            let d = sub(a3(p), plane.origin);
            [dot(d, u), dot(d, v)]
        };
        let vertices: Vec<Vec2> = out.vertices.iter().map(|&p| to2(p)).collect();
        let idx = |i: i32| (i >= 0).then_some(i as usize);
        let mut pieces = Vec::with_capacity(out.kinds.len());
        for (k, &kind) in out.kinds.iter().enumerate() {
            let (lo, hi) = (out.offsets[k] as usize, out.offsets[k + 1] as usize);
            pieces.push(crate::loops::Piece {
                kind: match kind {
                    0 => crate::loops::PieceKind::Line,
                    1 => crate::loops::PieceKind::Arc,
                    _ => crate::loops::PieceKind::Sampled,
                },
                points: out.points[lo..hi].iter().map(|&p| to2(p)).collect(),
                v0: idx(out.v0[k]),
                v1: idx(out.v1[k]),
            });
        }
        Ok(crate::loops::chain(&vertices, &pieces))
    }

    fn min_distance(&self, a: ShapeId, b: ShapeId, n: usize) -> KResult<Vec<(f64, Vec3, Vec3)>> {
        let raw = ffi::min_distance(self.get(a, "min_distance")?, self.get(b, "min_distance")?)
            .map_err(err("min_distance"))?;
        let mut v: Vec<(f64, Vec3, Vec3)> =
            raw.into_iter().map(|p| (p.d, a3(p.a), a3(p.b))).collect();
        let key = |x: &(f64, Vec3, Vec3)| [x.0, x.1[0], x.1[1], x.1[2], x.2[0], x.2[1], x.2[2]];
        v.sort_by(|x, y| {
            key(x)
                .iter()
                .zip(key(y).iter())
                .map(|(p, q)| p.total_cmp(q))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        v.dedup_by(|x, y| key(x) == key(y));
        v.truncate(n);
        Ok(v)
    }

    fn nearest(&self, s: ShapeId, points: &[Vec3]) -> KResult<Vec<(f64, FaceIdx)>> {
        let pts: Vec<ffi::V3> = points.iter().map(|&p| v3(p)).collect();
        let raw = ffi::nearest(self.get(s, "nearest")?, &pts).map_err(err("nearest"))?;
        raw.into_iter()
            .enumerate()
            .map(|(i, r)| {
                if r.ok {
                    Ok((r.d, r.face))
                } else {
                    Err(KernelError {
                        op: "nearest",
                        message: format!("nearest: no distance found for point {i}"),
                    })
                }
            })
            .collect()
    }

    fn inertia(&self, s: ShapeId) -> KResult<Inertia> {
        let r = ffi::inertia(self.get(s, "inertia")?).map_err(err("inertia"))?;
        let mut pairs = [(r.m1, r.a1), (r.m2, r.a2), (r.m3, r.a3)];
        pairs.sort_by(|x, y| x.0.total_cmp(&y.0));
        Ok(Inertia {
            mass: r.mass,
            center: nz(a3(r.center)),
            axes: pairs.map(|(_, a)| canonical_dir(a3(a))),
            moments: pairs.map(|(m, _)| m),
        })
    }

    fn face_adjacency(&self, s: ShapeId) -> KResult<Vec<Vec<FaceIdx>>> {
        let mut offsets = Vec::new();
        let flat = ffi::face_adjacency(self.get(s, "face_adjacency")?, &mut offsets)
            .map_err(err("face_adjacency"))?;
        Ok(offsets
            .windows(2)
            .map(|w| flat[w[0] as usize..w[1] as usize].to_vec())
            .collect())
    }
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: Vec3, k: f64) -> Vec3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: Vec3) -> Vec3 {
    let n = dot(a, a).sqrt();
    if n < 1e-300 {
        [0.0; 3]
    } else {
        scale(a, 1.0 / n)
    }
}
/// The point of the line through `p` along unit `d` nearest the origin.
fn foot(p: Vec3, d: Vec3) -> Vec3 {
    sub(p, scale(d, dot(p, d)))
}

/// No negative zeros in results (they would print as `-0`).
fn nz(v: Vec3) -> Vec3 {
    v.map(|c| if c == 0.0 { 0.0 } else { c })
}

fn surface(s: ffi::SurfaceOut) -> Surface {
    let (a, b) = (nz(a3(s.a)), a3(s.b));
    match s.kind {
        0 => {
            let n = nz(unit(b));
            Surface::Plane {
                origin: nz(scale(n, dot(a, n))),
                normal: n,
            }
        }
        1 => {
            let axis = canonical_dir(b);
            Surface::Cylinder {
                origin: nz(foot(a, axis)),
                axis,
                radius: s.r1,
                sweep: s.sweep,
                concave: s.concave,
            }
        }
        2 => Surface::Cone {
            apex: a,
            axis: nz(unit(b)),
            half_angle: s.r1,
            concave: s.concave,
        },
        3 => Surface::Sphere {
            center: a,
            radius: s.r1,
            concave: s.concave,
        },
        4 => Surface::Torus {
            center: a,
            axis: canonical_dir(b),
            major: s.r1,
            minor: s.r2,
            concave: s.concave,
        },
        k => Surface::Other { kind: k },
    }
}
