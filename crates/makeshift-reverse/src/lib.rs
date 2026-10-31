//! Reverse-engineering analysis on plain data (concept
//! `docs/design/reverse-engineering.md` section 4.1).
//!
//! Kernel- and evaluator-independent: the CLI converts kernel face tables and
//! section loops into the types of [`types`] and gets grouped faces, frame
//! proposals, mirror planes, solid relations, comparison summaries and section
//! analysis/SVG/PNG back, as data plus text and JSON renderers. Phase 3
//! (concept section 3.11 and 3.4): [`decode`] classifies measured values
//! (T10), [`features`] proposes feature candidates (T11), and [`sketchfit`]
//! turns section loops into a rounded `sketch` block (T12; the caller
//! verifies it with the kernel).
//!
//! Phase 2 works on plain triangle meshes ([`mesh::Mesh`], with the B-rep
//! face of each triangle): deterministic surface samples ([`sample`]), a BVH
//! with exact closest points and signed distances ([`bvh`]), the two-way
//! surface deviation of a model against a reference with clusters by face
//! and a verdict ([`mod@deviation`]), face-by-face matching with parameter hints
//! ([`facematch`]), and rigid ICP alignment with mirror detection and
//! snapping to round values ([`align`]).
//!
//! Everything is deterministic (no hash iteration, no RNG, fixed number
//! formatting: three decimals, six for unit vectors, never `-0.000`) and
//! panic-free on input-derived data: malformed numbers (NaN, zero vectors)
//! degrade to "no match" instead of failing.

pub mod align;
pub mod bvh;
pub mod decode;
pub mod deviation;
pub mod facematch;
pub mod features;
pub mod fmt;
pub mod frame;
pub mod group;
pub mod mesh;
pub mod relations;
pub mod sample;
pub mod section;
pub mod sketchfit;
pub mod summary;
pub mod symmetry;
pub mod types;
pub mod vec;
pub mod view;

#[cfg(test)]
mod meshutil;
#[cfg(test)]
mod testutil;

pub use align::{
    AlignOptions, AlignResult, Guess, Pose, Snapped, fit_rigid, inertia_guesses, point_frame,
    snap_pose,
};
pub use bvh::{Bvh, Nearest};
pub use deviation::{Cluster, Deviation, DeviationOptions, Direction, deviation};
pub use facematch::{FaceHint, FaceMatch, FacePair, match_faces};
pub use fmt::Json;
pub use frame::{FrameCandidate, FrameSource, propose_frames, propose_frames_solids};
pub use group::{FaceGroup, MergedFace, PlaneAngle, group_faces, merged_faces};
pub use mesh::Mesh;
pub use relations::{Nudge, ParallelPair, Relations, SharedPlane, relations};
pub use sample::{Sample, Samples, sample_surface};
pub use section::{
    LoopInfo, LoopRole, SegInfo, SegKind, SvgOptions, analyse_loops, section_png, section_svg,
};
pub use summary::{CompareSummary, TypeCounts, compare_summary};
pub use symmetry::{MirrorPlane, mirror_planes};
pub use types::{Face, Frame, Seg, Solid, Surface, SurfaceKind, Vec2, Vec3};
