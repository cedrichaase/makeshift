// makeshift OCCT facade.
//
// A deliberately small C++ surface over OCCT, bridged to Rust with cxx
// (src/ffi.rs). OCCT types never cross the bridge: Rust sees `Shape` as an
// opaque type and talks about sub-shapes by 0-based index into the shape's
// indexed face/edge maps, which are built once when the Shape is created.
#pragma once

#include <cstdint>
#include <memory>
#include <vector>

#include <TopTools_IndexedMapOfShape.hxx>
#include <TopoDS_Shape.hxx>

#include "rust/cxx.h"

namespace makeshift {

struct V3;
struct ProfileSeg;
struct NamedFaces;
struct SubHist;
struct FaceInfo;
struct EdgeInfo;
struct MeshOut;
struct EdgePolylines;
struct Seg2;
struct RegionOp;
struct BBox;
struct Cancel;

class Shape {
 public:
  explicit Shape(TopoDS_Shape s);
  TopoDS_Shape shape;
  TopTools_IndexedMapOfShape faces;  // 1-based in OCCT, 0-based across the bridge
  TopTools_IndexedMapOfShape edges;
};

struct ShapeList {
  std::vector<const Shape*> items;
};
// Face infos by face (TopoDS_Shape::IsEqual: same TShape, location and
// orientation), shared by every shape of one kernel. Every FaceInfo field
// depends only on the face, so a face that an op keeps keeps its info.
class FaceInfoCache {
 public:
  FaceInfoCache();
  ~FaceInfoCache();
  struct Impl;
  std::unique_ptr<Impl> impl;
};
std::unique_ptr<FaceInfoCache> new_face_info_cache();

std::unique_ptr<ShapeList> new_shape_list();
void shape_list_push(ShapeList& list, const Shape& s);
std::unique_ptr<Shape> make_compound(const ShapeList& list, rust::Vec<SubHist>& hist);

std::unique_ptr<Shape> make_box(V3 origin, V3 size, rust::Vec<NamedFaces>& named);
std::unique_ptr<Shape> make_cylinder(V3 base, V3 axis, double radius, double height,
                                     rust::Vec<NamedFaces>& named);
std::unique_ptr<Shape> extrude(V3 origin, V3 normal, V3 u_axis, rust::Slice<const ProfileSeg> segs,
                               double distance, rust::Vec<NamedFaces>& named,
                               rust::Vec<rust::String>& notes);
std::unique_ptr<Shape> boolean_op(uint8_t op, const Shape& a, const Shape& b,
                                  rust::Vec<SubHist>& hist, const Cancel& cancel);
std::unique_ptr<Shape> fillet(const Shape& s, rust::Slice<const uint32_t> edges, double radius,
                              rust::Vec<SubHist>& hist, const Cancel& cancel);
std::unique_ptr<Shape> shell(const Shape& s, rust::Slice<const uint32_t> remove_faces,
                             double thickness, rust::Vec<SubHist>& hist, const Cancel& cancel);

std::unique_ptr<Shape> extrude_profile(V3 origin, V3 normal, V3 u_axis, rust::Slice<const Seg2> segs,
                                       rust::Slice<const RegionOp> program, double distance, double draft,
                                       rust::Vec<NamedFaces>& named, rust::Vec<rust::String>& notes);
std::unique_ptr<Shape> revolve_profile(V3 origin, V3 normal, V3 u_axis, rust::Slice<const Seg2> segs,
                                       rust::Slice<const RegionOp> program, V3 axis_origin, V3 axis_dir,
                                       double angle, rust::Vec<NamedFaces>& named,
                                       rust::Vec<rust::String>& notes);
std::unique_ptr<Shape> extrude_faces(const Shape& s, rust::Slice<const uint32_t> faces, double distance,
                                     double draft, rust::Vec<NamedFaces>& named);
std::unique_ptr<Shape> make_sphere(V3 center, double radius, rust::Vec<NamedFaces>& named);
std::unique_ptr<Shape> chamfer(const Shape& s, rust::Slice<const uint32_t> edges, double dist,
                               rust::Vec<SubHist>& hist, const Cancel& cancel);
std::unique_ptr<Shape> transform_shape(const Shape& s, uint8_t kind, V3 a, V3 b, double angle,
                                       rust::Vec<SubHist>& hist);
std::unique_ptr<Shape> unify(const Shape& s, rust::Vec<SubHist>& hist);
BBox bbox(const Shape& s);

uint32_t face_count(const Shape& s);
uint32_t edge_count(const Shape& s);
rust::Vec<FaceInfo> face_infos(const Shape& s, FaceInfoCache& cache);
rust::Vec<EdgeInfo> edge_infos(const Shape& s);
rust::Vec<uint32_t> face_edges(const Shape& s, uint32_t face);
uint32_t solid_count(const Shape& s);
uint32_t shell_count(const Shape& s);
double volume(const Shape& s);
double surface_area(const Shape& s);
bool is_valid(const Shape& s);
void tessellate(const Shape& s, double lin_defl, double ang_defl, bool keep, MeshOut& out);
void edge_polylines(const Shape& s, double lin_defl, double ang_defl, EdgePolylines& out);
rust::Vec<double> face_distances(const Shape& s, rust::Slice<const uint32_t> faces, V3 p);

std::unique_ptr<Shape> revolve_faces(const Shape& s, rust::Slice<const uint32_t> faces, V3 axis_origin,
                                     V3 axis_dir, double angle, rust::Vec<NamedFaces>& named);
rust::Vec<uint8_t> write_step(const ShapeList& list, rust::Slice<const rust::String> names);

// STEP import and analysis queries (reverse engineering, ADR 0008)
struct StepReadInfo;
struct SurfaceOut;
struct CurveOut;
struct SectionOut;
struct DistPair;
struct Nearest;
struct InertiaOut;

// Shapes owned by the facade until Rust takes them one by one.
class ShapeVec {
 public:
  ShapeVec();
  ~ShapeVec();
  std::vector<std::unique_ptr<Shape>> items;
};
uint32_t shape_vec_len(const ShapeVec& v);
std::unique_ptr<Shape> shape_vec_take(ShapeVec& v, uint32_t i);

std::unique_ptr<ShapeVec> read_step(rust::Slice<const uint8_t> bytes, const Cancel& cancel,
                                    StepReadInfo& info);
rust::Vec<SurfaceOut> surfaces(const Shape& s);
rust::Vec<CurveOut> curves(const Shape& s);
void section(const Shape& s, V3 origin, V3 normal, SectionOut& out);
rust::Vec<DistPair> min_distance(const Shape& a, const Shape& b);
rust::Vec<Nearest> nearest(const Shape& s, rust::Slice<const V3> points);
InertiaOut inertia(const Shape& s);
rust::Vec<uint32_t> face_adjacency(const Shape& s, rust::Vec<uint32_t>& offsets);

}  // namespace makeshift
