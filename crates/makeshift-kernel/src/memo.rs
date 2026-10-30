//! A [`Kernel`] that reuses op results across evaluations (ADR 0002).
//!
//! The app evaluates the whole source on every edit, but edits are usually
//! local: changing the last body shouldn't rebuild the ones before it.
//! [`MemoKernel`] wraps a kernel that lives as long as the editor and
//! caches every op that makes a shape by a structural key:
//!
//! - the op and its exact arguments (floats by their bits, profile tags
//!   included),
//! - the keys of its input shapes, as the cache entries that made them, so
//!   no [`ShapeId`] from an earlier evaluation leaks into a key,
//! - whether rebuilt shapes are checked ([`Kernel::set_check_rebuilds`]),
//! - and how often the same op has already run in this evaluation, so two
//!   identical calls still give two distinct shapes, as they would on a
//!   fresh kernel.
//!
//! A hit returns the same [`OpResult`]: the same shape, history and named
//! faces. Shapes never change once made, so face indices and everything
//! derived from them stay valid. Errors (cancellation included) are never
//! cached.
//!
//! The wrapped kernel must not leave anything on a shape that changes later
//! results; for OCCT that means meshing without keeping triangulations
//! ([`crate::OcctKernel::set_keep_meshes`]).
//!
//! **Eviction:** [`MemoKernel::finish`] releases the shapes of every entry
//! that no evaluation used since the previous `finish`. Callers hold
//! shapes only between those calls; [`Kernel::release`] is a no-op here.
//!
//! **STEP imports** ([`Kernel::read_step`]) are keyed by a 128-bit hash of
//! the bytes (two SipHash passes with fixed keys) and their length, so a
//! reference is parsed once per content. Each imported solid is an entry
//! of its own, so ops on it are keyed like ops on any cached shape, and
//! the import is dropped when [`MemoKernel::finish`] evicts its solids.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use crate::*;

/// Cache counters since [`MemoKernel::take_stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoStats {
    /// Ops answered from the cache.
    pub hits: u64,
    /// Ops the wrapped kernel ran.
    pub misses: u64,
    /// Shapes released by [`MemoKernel::finish`].
    pub evicted: u64,
}

type EntryId = u64;

struct Entry {
    key: Option<Vec<u8>>,
    result: OpResult,
    /// Used since the last [`MemoKernel::finish`].
    used: bool,
}

/// See the module docs.
pub struct MemoKernel<K: Kernel> {
    inner: K,
    entries: HashMap<EntryId, Entry>,
    by_key: HashMap<Vec<u8>, EntryId>,
    /// The entry that made each shape.
    owner: HashMap<ShapeId, EntryId>,
    /// How often each key has been asked for in this evaluation.
    seen: HashMap<Vec<u8>, u32>,
    next: EntryId,
    check_rebuilds: bool,
    /// Queries of cached shapes whose answer costs time in proportion to
    /// the shape, which the app asks again on every render.
    valid: RefCell<HashMap<ShapeId, bool>>,
    meshes: RefCell<HashMap<(ShapeId, u64, u64), Mesh>>,
    polylines: RefCell<HashMap<(ShapeId, u64, u64), Vec<Vec<Vec3>>>>,
    /// STEP imports by key, with the entries of their solids.
    steps: HashMap<Vec<u8>, (StepImport, Vec<EntryId>)>,
    stats: MemoStats,
}

/// A 128-bit content hash of `bytes`, plus their length.
fn content_key(bytes: &[u8]) -> [u8; 24] {
    let mut out = [0u8; 24];
    for (k, salt) in [0u8, 1].into_iter().enumerate() {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        bytes.hash(&mut h);
        out[8 * k..8 * k + 8].copy_from_slice(&h.finish().to_le_bytes());
    }
    out[16..].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
    out
}

/// Builds a structural key.
struct Key(Option<Vec<u8>>);

impl Key {
    fn new(op: &str, check: bool) -> Key {
        let mut k = Key(Some(Vec::with_capacity(64)));
        k.str(op).u32(check as u32);
        k
    }
    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        if let Some(v) = &mut self.0 {
            v.extend_from_slice(b);
        }
        self
    }
    fn u32(&mut self, x: u32) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }
    fn f(&mut self, x: f64) -> &mut Self {
        self.bytes(&x.to_bits().to_le_bytes())
    }
    fn v2(&mut self, v: Vec2) -> &mut Self {
        self.f(v[0]).f(v[1])
    }
    fn v3(&mut self, v: Vec3) -> &mut Self {
        self.f(v[0]).f(v[1]).f(v[2])
    }
    fn str(&mut self, s: &str) -> &mut Self {
        self.u32(s.len() as u32).bytes(s.as_bytes())
    }
    fn idx(&mut self, xs: &[u32]) -> &mut Self {
        self.u32(xs.len() as u32);
        for &x in xs {
            self.u32(x);
        }
        self
    }
    /// An input shape, by the entry that made it. A shape the cache didn't
    /// make has no key, and neither has the op.
    fn shape(&mut self, owner: &HashMap<ShapeId, EntryId>, s: ShapeId) -> &mut Self {
        match owner.get(&s) {
            Some(&e) => self.bytes(&e.to_le_bytes()),
            None => {
                self.0 = None;
                self
            }
        }
    }
    fn plane(&mut self, p: &Plane) -> &mut Self {
        self.v3(p.origin).v3(p.normal).v3(p.u_axis)
    }
    fn profile(&mut self, p: &Profile) -> &mut Self {
        self.u32(p.loops.len() as u32);
        for l in &p.loops {
            match l {
                ProfileLoop::Polyline { points, tags } => {
                    self.u32(0).u32(points.len() as u32);
                    for &pt in points {
                        self.v2(pt);
                    }
                    self.u32(tags.len() as u32);
                    for t in tags {
                        self.str(t);
                    }
                }
                ProfileLoop::Circle {
                    center,
                    radius,
                    tag,
                } => {
                    self.u32(1).v2(*center).f(*radius).str(tag);
                }
            }
        }
        self
    }
    fn region(&mut self, r: &Region) -> &mut Self {
        self.u32(r.loops.len() as u32);
        for l in &r.loops {
            match l {
                RegionLoop::Circle {
                    center,
                    radius,
                    tag,
                } => {
                    self.u32(0).v2(*center).f(*radius).str(tag);
                }
                RegionLoop::Path(segs) => {
                    self.u32(1).u32(segs.len() as u32);
                    for s in segs {
                        match s {
                            Seg::Line { a, b, tag } => self.u32(0).v2(*a).v2(*b).str(tag),
                            Seg::Arc { a, m, b, tag } => self.u32(1).v2(*a).v2(*m).v2(*b).str(tag),
                            Seg::Bezier { a, c1, c2, b, tag } => {
                                self.u32(2).v2(*a).v2(*c1).v2(*c2).v2(*b).str(tag)
                            }
                        };
                    }
                }
            }
        }
        self.u32(r.program.len() as u32);
        for op in &r.program {
            match *op {
                RegionOp::Loop(i) => self.u32(0).u32(i),
                RegionOp::Union => self.u32(1),
                RegionOp::Difference => self.u32(2),
                RegionOp::Intersection => self.u32(3),
                RegionOp::Disjoint => self.u32(4),
            };
        }
        self
    }
    fn transform(&mut self, t: &Transform) -> &mut Self {
        match *t {
            Transform::Translate(v) => self.u32(0).v3(v),
            Transform::Rotate {
                origin,
                axis,
                angle,
            } => self.u32(1).v3(origin).v3(axis).f(angle),
            Transform::Mirror { origin, normal } => self.u32(2).v3(origin).v3(normal),
            Transform::Scale { origin, factors } => self.u32(3).v3(origin).v3(factors),
        }
    }
}

impl<K: Kernel> MemoKernel<K> {
    pub fn new(inner: K) -> Self {
        MemoKernel {
            inner,
            entries: HashMap::new(),
            by_key: HashMap::new(),
            owner: HashMap::new(),
            seen: HashMap::new(),
            next: 0,
            check_rebuilds: true,
            valid: RefCell::default(),
            meshes: RefCell::default(),
            polylines: RefCell::default(),
            steps: HashMap::new(),
            stats: MemoStats::default(),
        }
    }

    pub fn inner(&self) -> &K {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut K {
        &mut self.inner
    }

    /// Counters since the last call.
    pub fn take_stats(&mut self) -> MemoStats {
        std::mem::take(&mut self.stats)
    }

    /// Number of cached shapes.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Releases every shape that no evaluation used since the previous
    /// call. Call it after an evaluation that ran to the end (not one that
    /// was cancelled: the earlier results are still the best guess for the
    /// next one), once its shapes are no longer needed beyond the next
    /// evaluation.
    pub fn finish(&mut self) {
        let stale: Vec<EntryId> = self
            .entries
            .iter()
            .filter(|(_, e)| !e.used)
            .map(|(&id, _)| id)
            .collect();
        for id in &stale {
            let e = self.entries.remove(id).expect("listed entry");
            if let Some(k) = &e.key {
                self.by_key.remove(k);
            }
            let s = e.result.shape;
            self.owner.remove(&s);
            self.valid.borrow_mut().remove(&s);
            self.meshes.borrow_mut().retain(|k, _| k.0 != s);
            self.polylines.borrow_mut().retain(|k, _| k.0 != s);
            self.inner.release(s);
        }
        // an import whose solids were evicted (all at once: they are used
        // together) goes with them
        let entries = &self.entries;
        self.steps
            .retain(|_, (_, ids)| ids.iter().all(|id| entries.contains_key(id)));
        for e in self.entries.values_mut() {
            e.used = false;
        }
        if !stale.is_empty() {
            self.stats.evicted += stale.len() as u64;
            self.inner.compact();
        }
    }

    /// Answers `key` from the cache, or runs `op` on the wrapped kernel and
    /// caches its result.
    fn op(&mut self, key: Key, op: impl FnOnce(&mut K) -> KResult<OpResult>) -> KResult<OpResult> {
        let key = key.0.map(|mut k| {
            let n = self.seen.entry(k.clone()).or_insert(0);
            k.extend_from_slice(&n.to_le_bytes());
            *n += 1;
            k
        });
        if let Some(k) = &key
            && let Some(id) = self.by_key.get(k)
        {
            let e = self.entries.get_mut(id).expect("keyed entry");
            e.used = true;
            self.stats.hits += 1;
            return Ok(e.result.clone());
        }
        let r = op(&mut self.inner)?;
        self.stats.misses += 1;
        let id = self.next;
        self.next += 1;
        if let Some(k) = &key {
            self.by_key.insert(k.clone(), id);
        }
        self.owner.insert(r.shape, id);
        self.entries.insert(
            id,
            Entry {
                key,
                result: r.clone(),
                used: true,
            },
        );
        Ok(r)
    }

    fn key(&self, op: &str) -> Key {
        Key::new(op, self.check_rebuilds)
    }
}

impl<K: Kernel> Kernel for MemoKernel<K> {
    fn make_box(&mut self, origin: Vec3, size: Vec3) -> KResult<OpResult> {
        let mut k = self.key("box");
        k.v3(origin).v3(size);
        self.op(k, |i| i.make_box(origin, size))
    }

    fn cylinder(&mut self, base: Vec3, axis: Vec3, radius: f64, height: f64) -> KResult<OpResult> {
        let mut k = self.key("cylinder");
        k.v3(base).v3(axis).f(radius).f(height);
        self.op(k, |i| i.cylinder(base, axis, radius, height))
    }

    fn extrude(&mut self, plane: &Plane, profile: &Profile, distance: f64) -> KResult<OpResult> {
        let mut k = self.key("extrude");
        k.plane(plane).profile(profile).f(distance);
        self.op(k, |i| i.extrude(plane, profile, distance))
    }

    fn boolean(&mut self, op: BoolOp, a: ShapeId, b: ShapeId) -> KResult<OpResult> {
        let mut k = self.key("boolean");
        k.u32(op as u32).shape(&self.owner, a).shape(&self.owner, b);
        self.op(k, |i| i.boolean(op, a, b))
    }

    fn fillet(&mut self, s: ShapeId, edges: &[EdgeIdx], radius: f64) -> KResult<OpResult> {
        let mut k = self.key("fillet");
        k.shape(&self.owner, s).idx(edges).f(radius);
        self.op(k, |i| i.fillet(s, edges, radius))
    }

    fn shell(&mut self, s: ShapeId, open: &[FaceIdx], thickness: f64) -> KResult<OpResult> {
        let mut k = self.key("shell");
        k.shape(&self.owner, s).idx(open).f(thickness);
        self.op(k, |i| i.shell(s, open, thickness))
    }

    fn extrude_region(
        &mut self,
        plane: &Plane,
        region: &Region,
        distance: f64,
        draft: f64,
    ) -> KResult<OpResult> {
        let mut k = self.key("extrude_region");
        k.plane(plane).region(region).f(distance).f(draft);
        self.op(k, |i| i.extrude_region(plane, region, distance, draft))
    }

    fn revolve_region(
        &mut self,
        plane: &Plane,
        region: &Region,
        axis_origin: Vec2,
        axis_dir: Vec2,
        angle: f64,
    ) -> KResult<OpResult> {
        let mut k = self.key("revolve_region");
        k.plane(plane)
            .region(region)
            .v2(axis_origin)
            .v2(axis_dir)
            .f(angle);
        self.op(k, |i| {
            i.revolve_region(plane, region, axis_origin, axis_dir, angle)
        })
    }

    fn extrude_faces(
        &mut self,
        s: ShapeId,
        faces: &[FaceIdx],
        distance: f64,
        draft: f64,
    ) -> KResult<OpResult> {
        let mut k = self.key("extrude_faces");
        k.shape(&self.owner, s).idx(faces).f(distance).f(draft);
        self.op(k, |i| i.extrude_faces(s, faces, distance, draft))
    }

    fn sphere(&mut self, center: Vec3, radius: f64) -> KResult<OpResult> {
        let mut k = self.key("sphere");
        k.v3(center).f(radius);
        self.op(k, |i| i.sphere(center, radius))
    }

    fn chamfer(&mut self, s: ShapeId, edges: &[EdgeIdx], distance: f64) -> KResult<OpResult> {
        let mut k = self.key("chamfer");
        k.shape(&self.owner, s).idx(edges).f(distance);
        self.op(k, |i| i.chamfer(s, edges, distance))
    }

    fn transform(&mut self, s: ShapeId, t: Transform) -> KResult<OpResult> {
        let mut k = self.key("transform");
        k.shape(&self.owner, s).transform(&t);
        self.op(k, |i| i.transform(s, t))
    }

    fn unify(&mut self, s: ShapeId) -> KResult<OpResult> {
        let mut k = self.key("unify");
        k.shape(&self.owner, s);
        self.op(k, |i| i.unify(s))
    }

    fn bbox(&self, s: ShapeId) -> KResult<(Vec3, Vec3)> {
        self.inner.bbox(s)
    }

    fn compound(&mut self, parts: &[ShapeId]) -> KResult<OpResult> {
        let mut k = self.key("compound");
        k.u32(parts.len() as u32);
        for &p in parts {
            k.shape(&self.owner, p);
        }
        self.op(k, |i| i.compound(parts))
    }

    /// Cached per shape and deflection (the wrapped kernel leaves nothing
    /// on the shape, so meshing it again would give the same mesh).
    fn mesh_with(&self, s: ShapeId, linear: f64, angular: f64) -> KResult<Mesh> {
        let key = (s, linear.to_bits(), angular.to_bits());
        if let Some(m) = self.meshes.borrow().get(&key) {
            return Ok(m.clone());
        }
        let m = self.inner.mesh_with(s, linear, angular)?;
        if self.owner.contains_key(&s) {
            self.meshes.borrow_mut().insert(key, m.clone());
        }
        Ok(m)
    }

    fn faces(&self, s: ShapeId) -> KResult<Vec<FaceInfo>> {
        self.inner.faces(s)
    }

    fn edges(&self, s: ShapeId) -> KResult<Vec<EdgeInfo>> {
        self.inner.edges(s)
    }

    fn face_edges(&self, s: ShapeId, face: FaceIdx) -> KResult<Vec<EdgeIdx>> {
        self.inner.face_edges(s, face)
    }

    /// Cached like [`MemoKernel::mesh_with`].
    fn edge_polylines(&self, s: ShapeId, linear: f64, angular: f64) -> KResult<Vec<Vec<Vec3>>> {
        let key = (s, linear.to_bits(), angular.to_bits());
        if let Some(p) = self.polylines.borrow().get(&key) {
            return Ok(p.clone());
        }
        let p = self.inner.edge_polylines(s, linear, angular)?;
        if self.owner.contains_key(&s) {
            self.polylines.borrow_mut().insert(key, p.clone());
        }
        Ok(p)
    }

    fn face_distances(&self, s: ShapeId, faces: &[FaceIdx], p: Vec3) -> KResult<Vec<f64>> {
        self.inner.face_distances(s, faces, p)
    }

    fn solid_count(&self, s: ShapeId) -> KResult<u32> {
        self.inner.solid_count(s)
    }

    fn shell_count(&self, s: ShapeId) -> KResult<u32> {
        self.inner.shell_count(s)
    }

    fn volume(&self, s: ShapeId) -> KResult<f64> {
        self.inner.volume(s)
    }

    fn surface_area(&self, s: ShapeId) -> KResult<f64> {
        self.inner.surface_area(s)
    }

    /// Cached per shape: a shape never changes, and the evaluator checks
    /// every body's final shape on every evaluation.
    fn is_valid(&self, s: ShapeId) -> KResult<bool> {
        if let Some(&v) = self.valid.borrow().get(&s) {
            return Ok(v);
        }
        let v = self.inner.is_valid(s)?;
        if self.owner.contains_key(&s) {
            self.valid.borrow_mut().insert(s, v);
        }
        Ok(v)
    }

    fn set_check_rebuilds(&mut self, on: bool) -> bool {
        self.check_rebuilds = on;
        self.inner.set_check_rebuilds(on)
    }

    fn cancelled(&self) -> bool {
        self.inner.cancelled()
    }

    fn mesh(&self, s: ShapeId, tolerance: f64) -> KResult<Mesh> {
        self.inner.mesh(s, tolerance)
    }

    /// A no-op: shapes are released by [`MemoKernel::finish`].
    fn release(&mut self, s: ShapeId) {
        if !self.owner.contains_key(&s) {
            self.inner.release(s);
        }
    }

    fn compact(&mut self) {
        self.inner.compact();
    }

    fn begin_evaluation(&mut self) {
        self.seen.clear();
        self.inner.begin_evaluation();
    }

    fn revolve_faces(
        &mut self,
        s: ShapeId,
        faces: &[FaceIdx],
        axis_origin: Vec3,
        axis_dir: Vec3,
        angle: f64,
    ) -> KResult<OpResult> {
        let mut k = self.key("revolve_faces");
        k.shape(&self.owner, s)
            .idx(faces)
            .v3(axis_origin)
            .v3(axis_dir)
            .f(angle);
        self.op(k, |i| {
            i.revolve_faces(s, faces, axis_origin, axis_dir, angle)
        })
    }

    fn write_step(&self, parts: &[(String, ShapeId)]) -> KResult<Vec<u8>> {
        self.inner.write_step(parts)
    }

    /// Cached by content (see the module docs).
    fn read_step(&mut self, bytes: &[u8]) -> KResult<StepImport> {
        let mut k = Key::new("read_step", false);
        k.bytes(&content_key(bytes));
        let key = k.0.map(|mut k| {
            let n = self.seen.entry(k.clone()).or_insert(0);
            k.extend_from_slice(&n.to_le_bytes());
            *n += 1;
            k
        });
        let Some(key) = key else {
            return self.inner.read_step(bytes);
        };
        if let Some((imp, ids)) = self.steps.get(&key) {
            for id in ids {
                if let Some(e) = self.entries.get_mut(id) {
                    e.used = true;
                }
            }
            self.stats.hits += 1;
            return Ok(imp.clone());
        }
        let imp = self.inner.read_step(bytes)?;
        self.stats.misses += 1;
        let mut ids = Vec::with_capacity(imp.solids.len());
        for s in &imp.solids {
            let id = self.next;
            self.next += 1;
            self.owner.insert(s.result.shape, id);
            self.entries.insert(
                id,
                Entry {
                    key: None,
                    result: s.result.clone(),
                    used: true,
                },
            );
            ids.push(id);
        }
        self.steps.insert(key, (imp.clone(), ids));
        Ok(imp)
    }

    fn surfaces(&self, s: ShapeId) -> KResult<Vec<Surface>> {
        self.inner.surfaces(s)
    }

    fn curves(&self, s: ShapeId) -> KResult<Vec<Curve>> {
        self.inner.curves(s)
    }

    fn section(&self, s: ShapeId, plane: &Plane) -> KResult<Vec<Vec<Seg>>> {
        self.inner.section(s, plane)
    }

    fn min_distance(&self, a: ShapeId, b: ShapeId, n: usize) -> KResult<Vec<(f64, Vec3, Vec3)>> {
        self.inner.min_distance(a, b, n)
    }

    fn nearest(&self, s: ShapeId, points: &[Vec3]) -> KResult<Vec<(f64, FaceIdx)>> {
        self.inner.nearest(s, points)
    }

    fn inertia(&self, s: ShapeId) -> KResult<Inertia> {
        self.inner.inertia(s)
    }

    fn face_adjacency(&self, s: ShapeId) -> KResult<Vec<Vec<FaceIdx>>> {
        self.inner.face_adjacency(s)
    }
}
