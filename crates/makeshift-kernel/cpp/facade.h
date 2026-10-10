// makeshift OCCT facade.
//
// A deliberately small C++ surface over OCCT, bridged to Rust with cxx
// (src/ffi.rs). OCCT types never cross the bridge: Rust sees `Shape` as an
// opaque type and talks about sub-shapes by 0-based index into the shape's
// indexed face/edge maps, which are built once when the Shape is created.
#pragma once

#include <cstdint>
#include <memory>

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

class Shape {
 public:
  explicit Shape(TopoDS_Shape s);
  TopoDS_Shape shape;
  TopTools_IndexedMapOfShape faces;  // 1-based in OCCT, 0-based across the bridge
  TopTools_IndexedMapOfShape edges;
};

std::unique_ptr<Shape> make_box(V3 origin, V3 size, rust::Vec<NamedFaces>& named);
std::unique_ptr<Shape> make_cylinder(V3 base, V3 axis, double radius, double height,
                                     rust::Vec<NamedFaces>& named);
std::unique_ptr<Shape> extrude(V3 origin, V3 normal, V3 u_axis, rust::Slice<const ProfileSeg> segs,
                               double distance, rust::Vec<NamedFaces>& named,
                               rust::Vec<rust::String>& notes);
std::unique_ptr<Shape> boolean_op(uint8_t op, const Shape& a, const Shape& b,
                                  rust::Vec<SubHist>& hist);
std::unique_ptr<Shape> fillet(const Shape& s, rust::Slice<const uint32_t> edges, double radius,
                              rust::Vec<SubHist>& hist);
std::unique_ptr<Shape> shell(const Shape& s, rust::Slice<const uint32_t> remove_faces,
                             double thickness, rust::Vec<SubHist>& hist);

uint32_t face_count(const Shape& s);
uint32_t edge_count(const Shape& s);
rust::Vec<FaceInfo> face_infos(const Shape& s);
rust::Vec<EdgeInfo> edge_infos(const Shape& s);
rust::Vec<uint32_t> face_edges(const Shape& s, uint32_t face);
uint32_t solid_count(const Shape& s);
double volume(const Shape& s);
bool is_valid(const Shape& s);
void tessellate(const Shape& s, double lin_defl, double ang_defl, MeshOut& out);

}  // namespace makeshift
