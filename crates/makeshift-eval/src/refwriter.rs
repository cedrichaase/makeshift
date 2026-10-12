//! The reference writer (spec §8, §13; design doc `docs/design/interaction.md`
//! §3.3–§3.4): turns a set of edges the user selected in the viewport into
//! the most stable reference text that resolves to exactly that set.
//!
//! In order of preference:
//! 1. `edge(a, b)` with generator names of the two adjacent faces, merged
//!    over the set where that resolves to the same edges (`edge(a, b + c)`,
//!    `edge(k.bottom, g.sides)`);
//! 2. a selector: a face's boundary loop `plate.top.edges`, or a feature's
//!    parallel edges `b.edges.parallel(z)`;
//! 3. a union of the above with `+`, up to three terms;
//! 4. picks `body.edge_near((x, y, z))`, one per edge (fragile).
//!
//! An expansion (the Loop and Parallel chips, §3.3) puts its selector first.
//!
//! Candidates are checked twice: natively here against the body's final
//! shape (cheap, prunes), and then by [`write_reference`], which resolves
//! every remaining candidate with the evaluator itself at the end of the
//! body ([`crate::evaluate_probe`]) and returns the first whose edges are
//! exactly the selection.
//!
//! A feature that is not bound can't be named in source. Its faces are
//! still usable through a **lazy binding** (spec §13): the result then
//! carries the text to insert before the feature's statement (`cut1 = `),
//! and verification runs with that binding in scope.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use makeshift_kernel::naming::Origin;
use makeshift_kernel::{
    CurveKind, EdgeIdx, EdgeInfo, FaceIdx, FaceInfo, Kernel, SurfaceKind, Vec3,
};
use makeshift_syntax::ast::{AstNode, Stmt};
use makeshift_syntax::{TextRange, TextSize};

use crate::eval::trim;
use crate::geom::{self, dot};
use crate::members::{PICK_ANGULAR_RAD, PICK_LINEAR_MM};
use crate::provenance::generator_text;
use crate::{Options, Outcome, Probe, ProbeValue};

/// How stable a written reference is (spec §8's three kinds).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stability {
    /// Generator names only: `edge(b.top, b.front)`.
    Generator,
    /// A query on the current state: `b.edges.parallel(z)`, `b.top.edges`.
    Selector,
    /// Positions: `b.edge_near((…))`.
    Pick,
}

impl Stability {
    pub fn as_str(self) -> &'static str {
        match self {
            Stability::Generator => "generator",
            Stability::Selector => "selector",
            Stability::Pick => "pick",
        }
    }
}

/// A binding to insert so that an unbound feature can be referenced
/// (spec §13 lazy naming): insert `text` at byte offset `at` (the start of
/// the feature's statement).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingInsert {
    pub at: TextSize,
    pub text: String,
}

/// A verified reference.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub reference: String,
    /// What it resolves to: final edge indices of the body, sorted.
    pub edges: Vec<EdgeIdx>,
    pub stability: Stability,
    pub binding: Option<BindingInsert>,
}

/// A selection expansion (design doc §3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expansion {
    /// All edges of one face adjacent to the edge: `face` if given (and
    /// adjacent), else the first adjacent planar face.
    Loop { face: Option<FaceIdx> },
    /// The straight edges of the edge's feature parallel to it.
    Parallel,
    /// Every edge of the edge's feature: `F.edges` (Same feature, §3.3).
    Feature,
}

/// One candidate reference with what it resolves to natively.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub text: String,
    pub stability: Stability,
    /// The timeline step that needs a lazy binding, if any.
    pub lazy: Option<usize>,
    pub edges: Vec<EdgeIdx>,
}

/// How a feature (timeline step) can be named at the end of its body.
#[derive(Clone, Debug)]
enum FeatName {
    /// Bound by a statement directly in the body block.
    Bound(String),
    /// Unbound, directly in the body block: a lazy binding is possible.
    Lazy { name: String, at: TextSize },
    /// Not nameable here (in a loop, a macro, a nested block).
    No,
}

/// A generator name usable in source.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Gen {
    /// Caps (`top`, `end`, ...) sort before sides.
    rank: u8,
    step: usize,
    key: String,
    text: String,
}

/// What the writer knows about one body's final shape.
pub struct Writer<'o> {
    outcome: &'o Outcome,
    body: usize,
    face_edges: Vec<Vec<EdgeIdx>>,
    edge_faces: Vec<Vec<FaceIdx>>,
    edges: Vec<EdgeInfo>,
    faces: Vec<FaceInfo>,
    /// Usable generator names per face, best first.
    face_gens: Vec<Vec<Gen>>,
    /// (step, key) → the faces it resolves to.
    gen_faces: BTreeMap<(usize, String), Vec<FaceIdx>>,
    feats: Vec<FeatName>,
    /// Edge polylines for picks (only when asked for).
    polylines: Option<Vec<Vec<Vec3>>>,
}

const CAPS: &[&str] = &["top", "bottom", "end", "start"];
/// The key of the synthetic `F.sides` name (no real key starts with NUL).
const SIDES_KEY: &str = "\u{0}sides";

fn feat_name(feats: &[FeatName], step: usize) -> Option<&str> {
    match feats.get(step)? {
        FeatName::Bound(n) | FeatName::Lazy { name: n, .. } => Some(n),
        FeatName::No => None,
    }
}
/// `.parallel` tolerance (members.rs uses the same 0.01 rad).
const PARALLEL_TOL: f64 = 0.01;

fn kerr(e: makeshift_kernel::KernelError) -> String {
    e.message
}

impl<'o> Writer<'o> {
    /// Collects the topology and names of `outcome.bodies[body]`'s final
    /// shape. `picks` also samples edges for `edge_near` fallbacks.
    pub fn new(
        k: &dyn Kernel,
        src: &str,
        outcome: &'o Outcome,
        body: usize,
        picks: bool,
    ) -> Result<Self, String> {
        let b = outcome
            .bodies
            .get(body)
            .ok_or_else(|| format!("there is no body #{body}"))?;
        let shape = b
            .shape
            .ok_or_else(|| format!("body `{}` has no material", b.name))?;
        let faces = k.faces(shape).map_err(kerr)?;
        let edges = k.edges(shape).map_err(kerr)?;
        let mut face_edges = Vec::with_capacity(faces.len());
        let mut edge_faces = vec![Vec::new(); edges.len()];
        for f in 0..faces.len() as FaceIdx {
            let fe = k.face_edges(shape, f).map_err(kerr)?;
            for &e in &fe {
                edge_faces[e as usize].push(f);
            }
            face_edges.push(fe);
        }
        let feats = feature_names(src, outcome, body);
        let origins = b.timeline.face_origins(k).map_err(kerr)?;
        let mut gen_faces: BTreeMap<(usize, String), Vec<FaceIdx>> = BTreeMap::new();
        let mut face_gens = Vec::with_capacity(origins.len());
        for (f, os) in origins.iter().enumerate() {
            for Origin { step, key } in os {
                gen_faces
                    .entry((*step, key.clone()))
                    .or_default()
                    .push(f as FaceIdx);
            }
        }
        // `F.sides`, as a name of every side face of F (all of them)
        let sides_of = |step: usize| -> Vec<FaceIdx> {
            let mut v: Vec<FaceIdx> = b.meta[step]
                .sides
                .iter()
                .filter_map(|k| gen_faces.get(&(step, k.clone())))
                .flatten()
                .copied()
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        let mut all_sides: BTreeMap<(usize, String), Vec<FaceIdx>> = BTreeMap::new();
        for os in &origins {
            let mut gens = Vec::new();
            let mut fallback = Vec::new();
            for Origin { step, key } in os {
                match make_gen(&feats, &outcome.entity_names, *step, key) {
                    Some(g) => gens.push(g),
                    // a side swept from an unnamed entity (`circle at: …`
                    // with no binding): only `F.sides` can name it
                    None if b.meta[*step].sides.contains(key) => {
                        if let Some(n) = feat_name(&feats, *step) {
                            let key = SIDES_KEY.to_string();
                            all_sides
                                .entry((*step, key.clone()))
                                .or_insert_with(|| sides_of(*step));
                            fallback.push(Gen {
                                rank: 1,
                                step: *step,
                                key,
                                text: format!("{n}.sides"),
                            });
                        }
                    }
                    None => {}
                }
            }
            // bound names before lazy ones, then caps first, then by step
            let lazy = |g: &Gen| matches!(feats[g.step], FeatName::Lazy { .. });
            gens.sort_by_key(|g| (lazy(g), g.clone()));
            fallback.sort_by_key(|g| (lazy(g), g.clone()));
            gens.extend(fallback);
            face_gens.push(gens);
        }
        gen_faces.extend(all_sides);
        let polylines = if picks {
            Some(
                k.edge_polylines(shape, PICK_LINEAR_MM, PICK_ANGULAR_RAD)
                    .map_err(kerr)?,
            )
        } else {
            None
        };
        Ok(Writer {
            outcome,
            body,
            face_edges,
            edge_faces,
            faces,
            edges,
            face_gens,
            gen_faces,
            feats,
            polylines,
        })
    }

    fn body_name(&self) -> &str {
        &self.outcome.bodies[self.body].name
    }

    /// The faces adjacent to edge `e` (one for a seam).
    pub fn edge_faces(&self, e: EdgeIdx) -> &[FaceIdx] {
        &self.edge_faces[e as usize]
    }

    fn degenerate(&self, e: EdgeIdx) -> bool {
        self.edges[e as usize].curve == CurveKind::Degenerate
    }

    fn line_dir(&self, e: EdgeIdx) -> Option<Vec3> {
        let ei = &self.edges[e as usize];
        if ei.curve != CurveKind::Line {
            return None;
        }
        geom::normalize(geom::sub(ei.p1, ei.p0))
    }

    /// `faces.edges` (degenerate edges dropped, as the evaluator does).
    fn loop_of(&self, faces: &[FaceIdx]) -> Vec<EdgeIdx> {
        let mut out: Vec<EdgeIdx> = faces
            .iter()
            .flat_map(|&f| self.face_edges[f as usize].iter().copied())
            .filter(|&e| !self.degenerate(e))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// `edge(a, b)`.
    fn shared(&self, a: &[FaceIdx], b: &[FaceIdx]) -> Vec<EdgeIdx> {
        let ea: BTreeSet<EdgeIdx> = a
            .iter()
            .flat_map(|&f| self.face_edges[f as usize].iter().copied())
            .collect();
        let eb: BTreeSet<EdgeIdx> = b
            .iter()
            .flat_map(|&f| self.face_edges[f as usize].iter().copied())
            .collect();
        ea.intersection(&eb).copied().collect()
    }

    fn faces_of(&self, g: &Gen) -> &[FaceIdx] {
        self.gen_faces
            .get(&(g.step, g.key.clone()))
            .map_or(&[], Vec::as_slice)
    }

    /// The faces of every generator name of a step (`F.edges` resolves all).
    fn feature_faces(&self, step: usize) -> Vec<FaceIdx> {
        let mut out: Vec<FaceIdx> = self
            .gen_faces
            .iter()
            .filter(|((s, _), _)| *s == step)
            .flat_map(|(_, f)| f.iter().copied())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn feat_text(&self, step: usize) -> Option<&str> {
        match &self.feats[step] {
            FeatName::Bound(n) | FeatName::Lazy { name: n, .. } => Some(n),
            FeatName::No => None,
        }
    }

    fn lazy_of(&self, step: usize) -> Option<usize> {
        matches!(self.feats[step], FeatName::Lazy { .. }).then_some(step)
    }

    /// The binding a lazily named step needs.
    pub fn binding(&self, step: usize) -> Option<BindingInsert> {
        match &self.feats[step] {
            FeatName::Lazy { name, at } => Some(BindingInsert {
                at: *at,
                text: format!("{name} = "),
            }),
            _ => None,
        }
    }

    /// The edges an expansion of `edge` selects.
    pub fn expand(&self, edge: EdgeIdx, how: Expansion) -> Result<Vec<EdgeIdx>, String> {
        if edge as usize >= self.edges.len() || self.degenerate(edge) {
            return Err(format!("there is no edge #{edge}"));
        }
        let adj = self.edge_faces(edge);
        match how {
            Expansion::Loop { face } => {
                let f = face
                    .filter(|f| adj.contains(f))
                    .or_else(|| adj.iter().copied().find(|&f| self.planar(f)))
                    .or_else(|| adj.first().copied())
                    .ok_or("the edge has no faces")?;
                Ok(self.loop_of(&[f]))
            }
            Expansion::Parallel => {
                let d = self
                    .line_dir(edge)
                    .ok_or("only a straight edge has parallel edges")?;
                let step = self
                    .edge_feature(edge)
                    .ok_or("no feature generated the edge's faces")?;
                let mut out: Vec<EdgeIdx> = self
                    .loop_of(&self.feature_faces(step))
                    .into_iter()
                    .filter(|&e| self.parallel(e, d))
                    .collect();
                if !out.contains(&edge) {
                    out.push(edge);
                    out.sort_unstable();
                }
                Ok(out)
            }
            Expansion::Feature => {
                let step = self
                    .edge_feature(edge)
                    .ok_or("no feature generated the edge's faces")?;
                Ok(self.loop_of(&self.feature_faces(step)))
            }
        }
    }

    fn parallel(&self, e: EdgeIdx, d: Vec3) -> bool {
        self.line_dir(e)
            .is_some_and(|t| dot(t, d).abs() > PARALLEL_TOL.cos())
    }

    /// The feature an edge belongs to: the latest step that generated both
    /// of its faces, else the latest step that generated either.
    fn edge_feature(&self, e: EdgeIdx) -> Option<usize> {
        let steps = |f: FaceIdx| -> BTreeSet<usize> {
            self.gen_faces
                .iter()
                .filter(|(_, fs)| fs.contains(&f))
                .map(|((s, _), _)| *s)
                .collect()
        };
        let adj = self.edge_faces(e);
        let sets: Vec<BTreeSet<usize>> = adj.iter().map(|&f| steps(f)).collect();
        let common: Option<usize> = match sets.as_slice() {
            [a, b] => a.intersection(b).max().copied(),
            [a] => a.iter().max().copied(),
            _ => None,
        };
        common.or_else(|| sets.iter().flatten().max().copied())
    }

    fn planar(&self, f: FaceIdx) -> bool {
        self.faces[f as usize].surface == SurfaceKind::Plane
    }

    fn planar_checked(&self, f: FaceIdx) -> bool {
        (f as usize) < self.faces.len() && self.planar(f)
    }

    /// The most stable reference to planar face `f` that is valid in a
    /// `sketch on:` slot appended at the end of the body (spec §8.1: a
    /// coplanar face set is fine), with the lazy binding it needs, if any.
    /// Checked natively: the generator name resolves to faces that are all
    /// planar and coplanar with `f` (the evaluator's own test). `None` if
    /// only a pick would name it.
    pub fn sketch_plane_reference(&self, f: FaceIdx) -> Option<(String, Option<BindingInsert>)> {
        if !self.planar_checked(f) {
            return None;
        }
        // as `plane_of` checks it: every face against the set's first
        let coplanar = |f0: &FaceInfo, g: FaceIdx| {
            let gi = &self.faces[g as usize];
            gi.surface == SurfaceKind::Plane
                && dot(gi.normal, f0.normal) >= 1.0 - 1e-9
                && dot(geom::sub(gi.centroid, f0.centroid), f0.normal).abs() <= 1e-6
        };
        self.face_gens[f as usize]
            .iter()
            .filter(|g| g.key != SIDES_KEY)
            .find(|g| {
                let faces = self.faces_of(g);
                let Some(&first) = faces.first() else {
                    return false;
                };
                let f0 = &self.faces[first as usize];
                faces.contains(&f) && faces.iter().all(|&x| coplanar(f0, x))
            })
            .map(|g| (g.text.clone(), self.binding(g.step)))
    }

    /// The best generator name of a face.
    fn face_gen(&self, f: FaceIdx) -> Option<&Gen> {
        self.face_gens[f as usize].first()
    }

    /// `edge(a, b)` for one edge, checked natively, without lazy bindings
    /// (for the face/edge table of a render). `None` if no generator pair
    /// names exactly this edge.
    pub fn single_edge_reference(&self, e: EdgeIdx) -> Option<String> {
        self.edge_between(&[e])
            .into_iter()
            .find(|c| c.lazy.is_none())
            .map(|c| c.text)
    }

    /// Every candidate for `set` (sorted, deduplicated final edge indices),
    /// best first, each natively resolving to exactly `set`.
    pub fn candidates(&self, set: &[EdgeIdx], prefer: Option<Expansion>) -> Vec<Candidate> {
        let mut set = set.to_vec();
        set.sort_unstable();
        set.dedup();
        if set.is_empty() || set.iter().any(|&e| e as usize >= self.edges.len()) {
            return Vec::new();
        }
        let between = self.edge_between(&set);
        let (loops, parallels) = self.selectors(&set);
        let unions = self.unions(&set);
        let picks = self.picks(&set);
        let mut out: Vec<Candidate> = match prefer {
            Some(Expansion::Loop { .. }) => [loops, between, parallels, unions, picks].concat(),
            Some(Expansion::Parallel | Expansion::Feature) => {
                [parallels, between, loops, unions, picks].concat()
            }
            None => [between, loops, parallels, unions, picks].concat(),
        };
        let mut seen = BTreeSet::new();
        out.retain(|c| c.edges == set && seen.insert(c.text.clone()));
        out
    }

    /// Single `edge(X, Y1 + Y2 …)` terms covering exactly `set`.
    fn edge_between(&self, set: &[EdgeIdx]) -> Vec<Candidate> {
        let Some(pairs) = self.pairs(set) else {
            return Vec::new();
        };
        let mut common: Vec<&Gen> = pairs[0].to_vec();
        common.retain(|g| pairs.iter().all(|p| p.contains(g)));
        common.sort();
        common.dedup();
        let mut out = Vec::new();
        for x in common {
            let others: Vec<&Gen> = pairs
                .iter()
                .map(|p| if p[0] == x { p[1] } else { p[0] })
                .collect();
            for c in self.between_terms(x, &others) {
                if c.edges == set {
                    out.push(c);
                }
            }
        }
        out
    }

    /// The generator names of each edge's two faces, or `None` if an edge
    /// is a seam or a face has no usable name.
    fn pairs(&self, set: &[EdgeIdx]) -> Option<Vec<[&Gen; 2]>> {
        set.iter()
            .map(|&e| match self.edge_faces(e) {
                [a, b] => {
                    let (ga, gb) = (self.face_gen(*a)?, self.face_gen(*b)?);
                    Some(if ga <= gb { [ga, gb] } else { [gb, ga] })
                }
                _ => None,
            })
            .collect()
    }

    /// `edge(x, others…)`, collapsed to `F.sides` where the others are
    /// sides of one feature, and spelled out.
    fn between_terms(&self, x: &Gen, others: &[&Gen]) -> Vec<Candidate> {
        let mut ys: Vec<&Gen> = others.to_vec();
        ys.sort();
        ys.dedup();
        let mut variants: Vec<(String, Vec<FaceIdx>, Vec<usize>)> = Vec::new();
        let steps: BTreeSet<usize> = ys.iter().map(|g| g.step).collect();
        if ys.len() > 1 && steps.len() == 1 {
            let step = ys[0].step;
            let sides = &self.outcome.bodies[self.body].meta[step].sides;
            if ys.iter().all(|g| sides.contains(&g.key))
                && let Some(f) = self.feat_text(step)
            {
                let faces: Vec<FaceIdx> = sides
                    .iter()
                    .flat_map(|k| self.faces_of_key(step, k).iter().copied())
                    .collect();
                variants.push((format!("{f}.sides"), faces, vec![step]));
            }
        }
        let faces: Vec<FaceIdx> = ys.iter().flat_map(|g| self.faces_of(g).to_vec()).collect();
        let text = ys
            .iter()
            .map(|g| g.text.as_str())
            .collect::<Vec<_>>()
            .join(" + ");
        variants.push((text, faces, ys.iter().map(|g| g.step).collect()));
        let mut out = Vec::new();
        for (ytext, yfaces, ysteps) in variants {
            let lazy: BTreeSet<usize> = ysteps
                .into_iter()
                .chain([x.step])
                .filter_map(|s| self.lazy_of(s))
                .collect();
            if lazy.len() > 1 {
                continue;
            }
            out.push(Candidate {
                text: format!("edge({}, {ytext})", x.text),
                stability: Stability::Generator,
                lazy: lazy.into_iter().next(),
                edges: self.shared(self.faces_of(x), &yfaces),
            });
        }
        out
    }

    fn faces_of_key(&self, step: usize, key: &str) -> &[FaceIdx] {
        self.gen_faces
            .get(&(step, key.to_string()))
            .map_or(&[], Vec::as_slice)
    }

    /// Face loops (`f.edges`) and parallel selectors (`F.edges.parallel(z)`,
    /// `F.edges`, `body.edges.parallel(z)`) that resolve to `set`.
    fn selectors(&self, set: &[EdgeIdx]) -> (Vec<Candidate>, Vec<Candidate>) {
        let mut loops = Vec::new();
        let mut adj: Vec<FaceIdx> = set
            .iter()
            .flat_map(|&e| self.edge_faces(e).iter().copied())
            .collect();
        adj.sort_unstable();
        adj.dedup();
        for f in adj {
            for g in &self.face_gens[f as usize] {
                let edges = self.loop_of(self.faces_of(g));
                if edges == set {
                    loops.push(Candidate {
                        text: format!("{}.edges", g.text),
                        stability: Stability::Selector,
                        lazy: self.lazy_of(g.step),
                        edges,
                    });
                }
            }
        }
        let mut parallels = Vec::new();
        let axis = set
            .iter()
            .map(|&e| self.line_dir(e).and_then(axis_of))
            .reduce(|a, b| if a == b { a } else { None })
            .flatten();
        // the features whose faces bound these edges, latest first
        let mut steps: BTreeSet<usize> = BTreeSet::new();
        for &e in set {
            for &f in self.edge_faces(e) {
                for ((s, _), fs) in &self.gen_faces {
                    if fs.contains(&f) {
                        steps.insert(*s);
                    }
                }
            }
        }
        for &step in steps.iter().rev() {
            let Some(name) = self.feat_text(step) else {
                continue;
            };
            let all = self.loop_of(&self.feature_faces(step));
            if let Some((a, d)) = axis {
                let edges: Vec<EdgeIdx> = all
                    .iter()
                    .copied()
                    .filter(|&e| self.parallel(e, d))
                    .collect();
                parallels.push(Candidate {
                    text: format!("{name}.edges.parallel({a})"),
                    stability: Stability::Selector,
                    lazy: self.lazy_of(step),
                    edges,
                });
            }
            parallels.push(Candidate {
                text: format!("{name}.edges"),
                stability: Stability::Selector,
                lazy: self.lazy_of(step),
                edges: all,
            });
        }
        if let Some((a, d)) = axis {
            let edges: Vec<EdgeIdx> = (0..self.edges.len() as EdgeIdx)
                .filter(|&e| !self.degenerate(e) && self.parallel(e, d))
                .collect();
            parallels.push(Candidate {
                text: format!("{}.edges.parallel({a})", self.body_name()),
                stability: Stability::Selector,
                lazy: None,
                edges,
            });
        }
        (loops, parallels)
    }

    /// A greedy union of `edge(...)` and face-loop terms, 2–3 terms.
    fn unions(&self, set: &[EdgeIdx]) -> Vec<Candidate> {
        let target: BTreeSet<EdgeIdx> = set.iter().copied().collect();
        let mut remaining = target.clone();
        let mut terms: Vec<Candidate> = Vec::new();
        while !remaining.is_empty() {
            if terms.len() == 3 {
                return Vec::new();
            }
            let rem: Vec<EdgeIdx> = remaining.iter().copied().collect();
            let mut options: Vec<Candidate> = Vec::new();
            // edge-between terms around each name of the remaining edges
            let mut names: Vec<&Gen> = Vec::new();
            for &e in &rem {
                if let Some(p) = self.pairs(&[e]) {
                    names.extend(p[0]);
                }
            }
            names.sort();
            names.dedup();
            for x in names {
                let group: Vec<EdgeIdx> = rem
                    .iter()
                    .copied()
                    .filter(|&e| self.pairs(&[e]).is_some_and(|p| p[0].contains(&x)))
                    .collect();
                let others: Vec<&Gen> = self
                    .pairs(&group)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| if p[0] == x { p[1] } else { p[0] })
                    .collect();
                options.extend(self.between_terms(x, &others));
            }
            // face loops inside the selection
            for &e in &rem {
                for &f in self.edge_faces(e) {
                    if let Some(g) = self.face_gen(f) {
                        let edges = self.loop_of(self.faces_of(g));
                        options.push(Candidate {
                            text: format!("{}.edges", g.text),
                            stability: Stability::Selector,
                            lazy: self.lazy_of(g.step),
                            edges,
                        });
                    }
                }
            }
            let lazy_now: BTreeSet<usize> = terms.iter().filter_map(|t| t.lazy).collect();
            let best = options
                .into_iter()
                .filter(|c| c.edges.iter().all(|e| target.contains(e)))
                .filter(|c| {
                    let mut l = lazy_now.clone();
                    l.extend(c.lazy);
                    l.len() <= 1
                })
                .map(|c| {
                    let n = c.edges.iter().filter(|e| remaining.contains(e)).count();
                    (n, c)
                })
                .filter(|(n, _)| *n > 0)
                .max_by(|(na, a), (nb, b)| {
                    na.cmp(nb)
                        .then(b.stability.cmp(&a.stability))
                        .then(b.text.len().cmp(&a.text.len()))
                        .then(b.text.cmp(&a.text))
                });
            let Some((_, c)) = best else {
                return Vec::new();
            };
            for e in &c.edges {
                remaining.remove(e);
            }
            terms.push(c);
        }
        if terms.len() < 2 {
            return Vec::new();
        }
        let stability = terms
            .iter()
            .map(|t| t.stability)
            .max()
            .unwrap_or(Stability::Generator);
        vec![Candidate {
            text: terms
                .iter()
                .map(|t| t.text.as_str())
                .collect::<Vec<_>>()
                .join(" + "),
            stability,
            lazy: terms.iter().find_map(|t| t.lazy),
            edges: set.to_vec(),
        }]
    }

    /// `body.edge_near(p) + …`, one pick per edge, at a point that is
    /// nearest to that edge.
    fn picks(&self, set: &[EdgeIdx]) -> Vec<Candidate> {
        let Some(polys) = &self.polylines else {
            return Vec::new();
        };
        let nearest = |p: Vec3| -> Option<EdgeIdx> {
            polys
                .iter()
                .enumerate()
                .filter(|(_, pl)| !pl.is_empty())
                .map(|(i, pl)| (geom::polyline_distance(pl, p), i as EdgeIdx))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                .map(|(_, i)| i)
        };
        let mut terms = Vec::new();
        for &e in set {
            let pl = &polys[e as usize];
            let mut tries = vec![self.edges[e as usize].mid];
            for t in [0.25, 0.75, 0.4, 0.6] {
                if let Some(p) = along(pl, t) {
                    tries.push(p);
                }
            }
            let Some(p) = tries
                .into_iter()
                .map(|p| p.map(round2))
                .find(|&p| nearest(p) == Some(e))
            else {
                return Vec::new();
            };
            terms.push(format!(
                "{}.edge_near(({}, {}, {}))",
                self.body_name(),
                fmt2(p[0]),
                fmt2(p[1]),
                fmt2(p[2])
            ));
        }
        vec![Candidate {
            text: terms.join(" + "),
            stability: Stability::Pick,
            lazy: None,
            edges: set.to_vec(),
        }]
    }
}

/// `x`, `y` or `z` for an axis-parallel direction.
fn axis_of(d: Vec3) -> Option<(&'static str, Vec3)> {
    let axes = [
        ("x", [1.0, 0.0, 0.0]),
        ("y", [0.0, 1.0, 0.0]),
        ("z", [0.0, 0.0, 1.0]),
    ];
    axes.into_iter()
        .find(|(_, a)| dot(d, *a).abs() > PARALLEL_TOL.cos())
}

/// The point a fraction `t` of the way along a polyline.
fn along(pl: &[Vec3], t: f64) -> Option<Vec3> {
    let lens: Vec<f64> = pl
        .windows(2)
        .map(|w| geom::norm(geom::sub(w[1], w[0])))
        .collect();
    let total: f64 = lens.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let mut left = t * total;
    for (w, l) in pl.windows(2).zip(&lens) {
        if left <= *l && *l > 0.0 {
            return Some(geom::add(
                w[0],
                geom::scale(geom::sub(w[1], w[0]), left / l),
            ));
        }
        left -= l;
    }
    pl.last().copied()
}

fn round2(x: f64) -> f64 {
    let r = (x * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

fn fmt2(x: f64) -> String {
    format!("{}", round2(x))
}

/// A usable generator name for `(step, key)`, or `None`.
fn make_gen(
    feats: &[FeatName],
    entities: &HashMap<u32, String>,
    step: usize,
    key: &str,
) -> Option<Gen> {
    let feature = match feats.get(step)? {
        FeatName::Bound(n) | FeatName::Lazy { name: n, .. } => n,
        FeatName::No => return None,
    };
    // `extrude_faces` names faces `edge<i>`: not a reference
    if key
        .strip_prefix("edge")
        .is_some_and(|r| r.parse::<u32>().is_ok())
    {
        return None;
    }
    let text = generator_text(feature, key, entities);
    if text.contains('#') {
        return None;
    }
    Some(Gen {
        rank: if CAPS.contains(&key) { 0 } else { 1 },
        step,
        key: key.to_string(),
        text,
    })
}

/// How each step of the body can be named at the body's end: bound by a
/// statement directly in the body block, lazily bindable (a bare command
/// directly in the block, run once), or not at all.
fn feature_names(src: &str, outcome: &Outcome, body: usize) -> Vec<FeatName> {
    let b = &outcome.bodies[body];
    let parse = makeshift_syntax::parse(src);
    // (statement range, command range, binding name)
    let mut direct: Vec<(TextRange, Option<String>)> = Vec::new();
    for s in parse.tree().stmts() {
        let Stmt::Body(bs) = s else { continue };
        if bs.name().is_none_or(|n| n.text() != b.name) {
            continue;
        }
        let Some(block) = bs.block() else { continue };
        for st in block.stmts() {
            match st {
                Stmt::Binding(bd) => {
                    if let (Some(n), Some(c)) = (bd.name(), bd.command()) {
                        direct.push((trim(c.syntax()), Some(n.text().to_string())));
                    }
                }
                Stmt::Command(c) => direct.push((trim(c.syntax()), None)),
                _ => {}
            }
        }
    }
    let mut uses: HashMap<TextRange, usize> = HashMap::new();
    for m in outcome.bodies.iter().flat_map(|b| &b.meta) {
        *uses.entry(m.range).or_default() += 1;
    }
    let mut taken = identifiers(src);
    let mut counters: HashMap<&str, u32> = HashMap::new();
    b.meta
        .iter()
        .map(|m| {
            let Some((_, bound)) = direct.iter().find(|(r, _)| *r == m.range) else {
                return FeatName::No;
            };
            if uses.get(&m.range).copied().unwrap_or(0) != 1 {
                return FeatName::No;
            }
            match bound {
                Some(n) => FeatName::Bound(n.clone()),
                None => {
                    let c = counters.entry(m.op).or_insert(0);
                    let name = loop {
                        *c += 1;
                        let n = format!("{}{}", m.op, c);
                        if !taken.contains(&n) {
                            break n;
                        }
                    };
                    taken.insert(name.clone());
                    FeatName::Lazy {
                        name,
                        at: m.range.start(),
                    }
                }
            }
        })
        .collect()
}

/// Every identifier-like word in the source (names a lazy binding avoids).
fn identifiers(src: &str) -> BTreeSet<String> {
    src.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The most stable reference to exactly `edges` (final edge indices of
/// `outcome.bodies[body]`), verified by evaluating every candidate at the
/// end of the body. `prefer` puts an expansion's selector first.
///
/// `k` must be the kernel `outcome` was evaluated with; `src` the source.
pub fn write_reference(
    k: &mut dyn Kernel,
    src: &str,
    outcome: &Outcome,
    body: usize,
    edges: &[EdgeIdx],
    prefer: Option<Expansion>,
) -> Result<Written, String> {
    let w = Writer::new(&*k, src, outcome, body, true)?;
    let mut set = edges.to_vec();
    set.sort_unstable();
    set.dedup();
    let cands = w.candidates(&set, prefer);
    if cands.is_empty() {
        return Err("no reference resolves to exactly these edges".into());
    }
    let mut bindings: Vec<(usize, String)> = cands
        .iter()
        .filter_map(|c| c.lazy)
        .filter_map(|s| w.feat_text(s).map(|n| (s, n.to_string())))
        .collect();
    bindings.sort();
    bindings.dedup();
    let probe = Probe {
        body: w.body_name().to_string(),
        bindings,
        exprs: cands.iter().map(|c| c.text.clone()).collect(),
    };
    let (_, results) = crate::evaluate_probe(
        k,
        src,
        &Options {
            overrides: Vec::new(),
        },
        probe,
    )
    .map_err(|f| format!("the source no longer evaluates: {f}"))?;
    for (c, r) in cands.iter().zip(&results) {
        if r.as_ref() == Ok(&ProbeValue::Edges(set.clone())) {
            return Ok(Written {
                reference: c.text.clone(),
                edges: set,
                stability: c.stability,
                binding: c.lazy.and_then(|s| w.binding(s)),
            });
        }
    }
    Err("no candidate reference resolved to exactly these edges".into())
}

/// A verified reference to a set of faces (see [`write_face_reference`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenFaces {
    pub reference: String,
    /// What it resolves to: final face indices of the body, sorted.
    pub faces: Vec<FaceIdx>,
    pub stability: Stability,
    pub binding: Option<BindingInsert>,
}

impl Writer<'_> {
    /// Candidates naming exactly `set` (sorted face indices), best first:
    /// generator names (`plate.end`, `l.side(r.left)`, `F.sides`), then for
    /// a planar face with an axis normal the selector
    /// `body.faces.where(normal: d).max(d)`. Checked natively.
    pub fn face_candidates(&self, set: &[FaceIdx]) -> Vec<Candidate> {
        let mut set = set.to_vec();
        set.sort_unstable();
        set.dedup();
        let Some(&f0) = set.first() else {
            return Vec::new();
        };
        if set.iter().any(|&f| f as usize >= self.faces.len()) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for g in &self.face_gens[f0 as usize] {
            let mut faces = self.faces_of(g).to_vec();
            faces.sort_unstable();
            faces.dedup();
            if faces == set {
                out.push(Candidate {
                    text: g.text.clone(),
                    stability: Stability::Generator,
                    lazy: self.lazy_of(g.step),
                    edges: Vec::new(),
                });
            }
        }
        // feature-level names: `F.sides`, `F.faces` (Same feature, §3.3)
        let steps: BTreeSet<usize> = self.face_gens[f0 as usize].iter().map(|g| g.step).collect();
        for step in steps {
            let Some(name) = self.feat_text(step) else {
                continue;
            };
            if self.sides_faces(step) == set {
                out.push(Candidate {
                    text: format!("{name}.sides"),
                    stability: Stability::Generator,
                    lazy: self.lazy_of(step),
                    edges: Vec::new(),
                });
            }
            if self.feature_faces(step) == set {
                out.push(Candidate {
                    text: format!("{name}.faces"),
                    stability: Stability::Generator,
                    lazy: self.lazy_of(step),
                    edges: Vec::new(),
                });
            }
        }
        let n = self.faces[f0 as usize].normal;
        let axis = [
            ([1.0, 0.0, 0.0], "x"),
            ([-1.0, 0.0, 0.0], "-x"),
            ([0.0, 1.0, 0.0], "y"),
            ([0.0, -1.0, 0.0], "-y"),
            ([0.0, 0.0, 1.0], "z"),
            ([0.0, 0.0, -1.0], "-z"),
        ]
        .into_iter()
        .find(|(a, _)| dot(*a, n) > PARALLEL_TOL.cos());
        if let Some((a, d)) = axis
            && set.iter().all(|&f| self.planar(f))
        {
            // the highest faces along `d` among those facing `d`, ties kept
            let facing: Vec<FaceIdx> = (0..self.faces.len() as FaceIdx)
                .filter(|&f| {
                    self.planar(f) && dot(self.faces[f as usize].normal, a) > PARALLEL_TOL.cos()
                })
                .collect();
            let best = facing
                .iter()
                .map(|&f| dot(self.faces[f as usize].centroid, a))
                .fold(f64::NEG_INFINITY, f64::max);
            let top: Vec<FaceIdx> = facing
                .into_iter()
                .filter(|&f| dot(self.faces[f as usize].centroid, a) >= best - 1e-6)
                .collect();
            if top == set {
                out.push(Candidate {
                    text: format!("{}.faces.where(normal: {d}).max({d})", self.body_name()),
                    stability: Stability::Selector,
                    lazy: None,
                    edges: Vec::new(),
                });
            }
        }
        let mut seen = BTreeSet::new();
        out.retain(|c| seen.insert(c.text.clone()));
        out
    }

    /// The faces `F.sides` resolves to (sorted), empty if F has no sides.
    fn sides_faces(&self, step: usize) -> Vec<FaceIdx> {
        let mut v: Vec<FaceIdx> = self.outcome.bodies[self.body].meta[step]
            .sides
            .iter()
            .flat_map(|k| self.faces_of_key(step, k).iter().copied())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// The feature a face belongs to: that of its best generator name, else
    /// the latest step that names it.
    fn face_feature(&self, f: FaceIdx) -> Option<usize> {
        if let Some(g) = self.face_gen(f) {
            return Some(g.step);
        }
        self.gen_faces
            .iter()
            .filter(|(_, fs)| fs.contains(&f))
            .map(|((s, _), _)| *s)
            .max()
    }

    /// Same feature for a face (design doc §3.3): the sides of its feature
    /// if it is one of them (`boss.sides`), else every face of the feature
    /// (`b.faces`). Sorted.
    pub fn expand_face(&self, f: FaceIdx) -> Result<Vec<FaceIdx>, String> {
        if f as usize >= self.faces.len() {
            return Err(format!("there is no face #{f}"));
        }
        let step = self
            .face_feature(f)
            .ok_or("no feature named this face")?;
        if self.feat_text(step).is_none() {
            return Err("its feature can't be named here (a loop, a macro or a nested block)".into());
        }
        let sides = self.sides_faces(step);
        Ok(if sides.contains(&f) {
            sides
        } else {
            self.feature_faces(step)
        })
    }

    /// Shared (design doc §3.3): the edges between two face sets. Two faces
    /// are the two sets; more are split by feature, which must give two
    /// groups. Sorted.
    pub fn shared_edges(&self, faces: &[FaceIdx]) -> Result<Vec<EdgeIdx>, String> {
        let mut set = faces.to_vec();
        set.sort_unstable();
        set.dedup();
        if set.iter().any(|&f| f as usize >= self.faces.len()) {
            return Err("a face is not in this body".into());
        }
        let (a, b): (Vec<FaceIdx>, Vec<FaceIdx>) = match set[..] {
            [x, y] => (vec![x], vec![y]),
            _ => {
                let mut groups: BTreeMap<Option<usize>, Vec<FaceIdx>> = BTreeMap::new();
                for &f in &set {
                    groups.entry(self.face_feature(f)).or_default().push(f);
                }
                let mut it = groups.into_values();
                match (it.next(), it.next(), it.next()) {
                    (Some(a), Some(b), None) => (a, b),
                    _ => {
                        return Err(
                            "Shared needs two faces, or the faces of two features".into(),
                        );
                    }
                }
            }
        };
        let edges: Vec<EdgeIdx> = self
            .shared(&a, &b)
            .into_iter()
            .filter(|&e| !self.degenerate(e))
            .collect();
        if edges.is_empty() {
            return Err("these faces share no edge".into());
        }
        Ok(edges)
    }
}

/// The most stable reference to exactly `faces` (final face indices of
/// `outcome.bodies[body]`), verified by evaluating every candidate at the
/// end of the body. Generator names and selectors only: when nothing
/// better than a pick names the faces, it is an error.
pub fn write_face_reference(
    k: &mut dyn Kernel,
    src: &str,
    outcome: &Outcome,
    body: usize,
    faces: &[FaceIdx],
) -> Result<WrittenFaces, String> {
    let w = Writer::new(&*k, src, outcome, body, false)?;
    let mut set = faces.to_vec();
    set.sort_unstable();
    set.dedup();
    let cands = w.face_candidates(&set);
    if cands.is_empty() {
        return Err("no generator name or selector names exactly this face".into());
    }
    let mut bindings: Vec<(usize, String)> = cands
        .iter()
        .filter_map(|c| c.lazy)
        .filter_map(|s| w.feat_text(s).map(|n| (s, n.to_string())))
        .collect();
    bindings.sort();
    bindings.dedup();
    let probe = Probe {
        body: w.body_name().to_string(),
        bindings,
        exprs: cands.iter().map(|c| c.text.clone()).collect(),
    };
    let (_, results) = crate::evaluate_probe(
        k,
        src,
        &Options {
            overrides: Vec::new(),
        },
        probe,
    )
    .map_err(|f| format!("the source no longer evaluates: {f}"))?;
    for (c, r) in cands.iter().zip(&results) {
        if r.as_ref() == Ok(&ProbeValue::Faces(set.clone())) {
            return Ok(WrittenFaces {
                reference: c.text.clone(),
                faces: set,
                stability: c.stability,
                binding: c.lazy.and_then(|s| w.binding(s)),
            });
        }
    }
    Err("no candidate reference resolved to exactly this face".into())
}
