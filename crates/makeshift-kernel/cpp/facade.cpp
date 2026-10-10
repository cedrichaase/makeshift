// makeshift OCCT facade implementation. See facade.h.
#include "facade.h"

#include "makeshift-kernel/src/ffi.rs.h"

#include <algorithm>
#include <cmath>
#include <map>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>

#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepAlgoAPI_BooleanOperation.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepBndLib.hxx>
#include <BRepBuilderAPI_MakeEdge.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakeShape.hxx>
#include <BRepBuilderAPI_MakeVertex.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepGProp_Face.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepOffsetAPI_MakeThickSolid.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <BRep_Tool.hxx>
#include <Bnd_Box.hxx>
#include <GProp_GProps.hxx>
#include <Message_Report.hxx>
#include <Poly_Triangulation.hxx>
#include <Standard_Failure.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Edge.hxx>
#include <TopoDS_Face.hxx>
#include <TopoDS_Vertex.hxx>
#include <TopoDS_Wire.hxx>
#include <gp_Ax2.hxx>
#include <gp_Ax3.hxx>
#include <gp_Circ.hxx>
#include <gp_Pln.hxx>

namespace makeshift {

// ---------------------------------------------------------------------------
// helpers

Shape::Shape(TopoDS_Shape s) : shape(std::move(s)) {
  TopExp::MapShapes(shape, TopAbs_FACE, faces);
  TopExp::MapShapes(shape, TopAbs_EDGE, edges);
}

namespace {

[[noreturn]] void fail(const std::string& msg) { throw std::runtime_error(msg); }

// Translate OCCT exceptions (which in 7.9 do not derive from std::exception)
// into std::runtime_error so cxx turns them into Rust `Err`.
template <class F>
auto guarded(const char* what, F&& f) -> decltype(f()) {
  try {
    return f();
  } catch (const Standard_Failure& e) {
    std::string m = std::string(what) + ": OCCT " + e.DynamicType()->Name();
    if (e.GetMessageString() && *e.GetMessageString()) m += std::string(": ") + e.GetMessageString();
    throw std::runtime_error(m);
  }
}

gp_Pnt P(const V3& v) { return gp_Pnt(v.x, v.y, v.z); }
gp_Dir D(const V3& v) {
  if (std::sqrt(v.x * v.x + v.y * v.y + v.z * v.z) < 1e-12) fail("zero-length direction");
  return gp_Dir(v.x, v.y, v.z);
}
V3 toV3(const gp_XYZ& p) {
  V3 v;
  v.x = p.X();
  v.y = p.Y();
  v.z = p.Z();
  return v;
}

void push_sorted_unique(rust::Vec<uint32_t>& out, std::vector<uint32_t> v) {
  std::sort(v.begin(), v.end());
  v.erase(std::unique(v.begin(), v.end()), v.end());
  for (auto i : v) out.push_back(i);
}

// Map every sub-shape of `kind` contained in `s` (s itself if it is of that
// kind) to its 0-based index in `map`. Returns how many were not found.
uint32_t indices_of(const TopoDS_Shape& s, TopAbs_ShapeEnum kind, const TopTools_IndexedMapOfShape& map,
                    std::vector<uint32_t>& out) {
  uint32_t lost = 0;
  if (s.ShapeType() == kind) {
    int i = map.FindIndex(s);
    if (i > 0)
      out.push_back(uint32_t(i - 1));
    else
      ++lost;
    return lost;
  }
  for (TopExp_Explorer ex(s, kind); ex.More(); ex.Next()) {
    int i = map.FindIndex(ex.Current());
    if (i > 0)
      out.push_back(uint32_t(i - 1));
    else
      ++lost;
  }
  return lost;
}

// Generic history extraction. Every OCCT algorithm we use derives from
// BRepBuilderAPI_MakeShape, which exposes Modified / Generated / IsDeleted.
// NB: Modified() and Generated() return a reference to one internal list
// that the next call overwrites, so each result is copied immediately.
void collect_history(BRepBuilderAPI_MakeShape& mk, const Shape& in, uint8_t operand, const Shape& out,
                     rust::Vec<SubHist>& hist) {
  auto run = [&](const TopTools_IndexedMapOfShape& m, uint8_t kind, TopAbs_ShapeEnum t,
                 const TopTools_IndexedMapOfShape& out_same) {
    for (int i = 1; i <= m.Extent(); ++i) {
      const TopoDS_Shape& s = m(i);
      SubHist h;
      h.operand = operand;
      h.kind = kind;
      h.index = uint32_t(i - 1);
      h.kept = -1;
      h.lost = 0;
      h.self_modified = false;
      h.deleted = mk.IsDeleted(s);
      TopTools_ListOfShape mod = mk.Modified(s);
      TopTools_ListOfShape gen = mk.Generated(s);
      std::vector<uint32_t> mods, gf, ge;
      for (TopTools_ListIteratorOfListOfShape it(mod); it.More(); it.Next()) {
        if (it.Value().IsSame(s)) h.self_modified = true;
        h.lost += indices_of(it.Value(), t, out_same, mods);
      }
      for (TopTools_ListIteratorOfListOfShape it(gen); it.More(); it.Next()) {
        const TopoDS_Shape& g = it.Value();
        TopAbs_ShapeEnum gt = g.ShapeType();
        if (gt == TopAbs_EDGE || gt == TopAbs_WIRE)
          indices_of(g, TopAbs_EDGE, out.edges, ge);
        else if (gt != TopAbs_VERTEX)
          indices_of(g, TopAbs_FACE, out.faces, gf);
      }
      {
        int k = out_same.FindIndex(s);
        h.present = k > 0 ? k - 1 : -1;
        if (!h.deleted && mod.IsEmpty()) h.kept = h.present;
      }
      push_sorted_unique(h.modified, mods);
      push_sorted_unique(h.gen_faces, gf);
      push_sorted_unique(h.gen_edges, ge);
      hist.push_back(std::move(h));
    }
  };
  run(in.faces, 0, TopAbs_FACE, out.faces);
  run(in.edges, 1, TopAbs_EDGE, out.edges);
}

std::string algo_errors(const BRepAlgoAPI_Algo& a) {
  std::ostringstream os;
  a.DumpErrors(os);
  return os.str();
}

FaceInfo face_info(const TopoDS_Face& f) {
  FaceInfo fi;
  BRepAdaptor_Surface ad(f, false);
  fi.surface = int(ad.GetType());
  GProp_GProps props;
  BRepGProp::SurfaceProperties(f, props);
  fi.area = props.Mass();
  fi.centroid = toV3(props.CentreOfMass().XYZ());
  // Normal at the middle of the parameter range; BRepGProp_Face accounts for
  // the face orientation, so this is the outward normal on a valid solid.
  BRepGProp_Face gf(f);
  double u1, u2, v1, v2;
  gf.Bounds(u1, u2, v1, v2);
  gp_Pnt p;
  gp_Vec n;
  gf.Normal(0.5 * (u1 + u2), 0.5 * (v1 + v2), p, n);
  if (n.Magnitude() > 1e-12) n.Normalize();
  fi.normal = toV3(n.XYZ());
  Bnd_Box bb;
  BRepBndLib::AddOptimal(f, bb, false, false);
  double x0, y0, z0, x1, y1, z1;
  bb.Get(x0, y0, z0, x1, y1, z1);
  fi.bb_min = toV3(gp_XYZ(x0, y0, z0));
  fi.bb_max = toV3(gp_XYZ(x1, y1, z1));
  return fi;
}

NamedFaces named(const char* tag, std::vector<uint32_t> faces) {
  NamedFaces n;
  n.tag = tag;
  push_sorted_unique(n.faces, std::move(faces));
  return n;
}

}  // namespace

// ---------------------------------------------------------------------------
// primitives

std::unique_ptr<Shape> make_box(V3 origin, V3 size, rust::Vec<NamedFaces>& out_named) {
  return guarded("box", [&] {
    if (size.x <= 0 || size.y <= 0 || size.z <= 0) fail("box: size must be positive");
    BRepPrimAPI_MakeBox mk(P(origin), size.x, size.y, size.z);
    mk.Build();
    if (!mk.IsDone()) fail("box: BRepPrimAPI_MakeBox failed");
    auto s = std::make_unique<Shape>(mk.Shape());
    // Roles by outward normal; unambiguous for a box.
    const char* names[6] = {"left", "right", "front", "back", "bottom", "top"};
    std::vector<uint32_t> buckets[6];
    for (int i = 1; i <= s->faces.Extent(); ++i) {
      FaceInfo fi = face_info(TopoDS::Face(s->faces(i)));
      int r = -1;
      if (fi.normal.x < -0.5) r = 0;
      else if (fi.normal.x > 0.5) r = 1;
      else if (fi.normal.y < -0.5) r = 2;
      else if (fi.normal.y > 0.5) r = 3;
      else if (fi.normal.z < -0.5) r = 4;
      else if (fi.normal.z > 0.5) r = 5;
      if (r >= 0) buckets[r].push_back(uint32_t(i - 1));
    }
    for (int r = 0; r < 6; ++r) out_named.push_back(named(names[r], buckets[r]));
    return s;
  });
}

std::unique_ptr<Shape> make_cylinder(V3 base, V3 axis, double radius, double height,
                                     rust::Vec<NamedFaces>& out_named) {
  return guarded("cylinder", [&] {
    if (radius <= 0 || height <= 0) fail("cylinder: radius and height must be positive");
    gp_Dir ax = D(axis);
    BRepPrimAPI_MakeCylinder mk(gp_Ax2(P(base), ax), radius, height);
    mk.Build();
    if (!mk.IsDone()) fail("cylinder: BRepPrimAPI_MakeCylinder failed");
    auto s = std::make_unique<Shape>(mk.Shape());
    std::vector<uint32_t> top, bottom, side;
    for (int i = 1; i <= s->faces.Extent(); ++i) {
      FaceInfo fi = face_info(TopoDS::Face(s->faces(i)));
      if (fi.surface != int(GeomAbs_Plane)) {
        side.push_back(uint32_t(i - 1));
        continue;
      }
      double d = fi.normal.x * ax.X() + fi.normal.y * ax.Y() + fi.normal.z * ax.Z();
      (d > 0 ? top : bottom).push_back(uint32_t(i - 1));
    }
    out_named.push_back(named("top", top));
    out_named.push_back(named("bottom", bottom));
    out_named.push_back(named("side", side));
    return s;
  });
}

// ---------------------------------------------------------------------------
// extrude

std::unique_ptr<Shape> extrude(V3 origin, V3 normal, V3 u_axis, rust::Slice<const ProfileSeg> segs,
                               double distance, rust::Vec<NamedFaces>& out_named,
                               rust::Vec<rust::String>& notes) {
  return guarded("extrude", [&] {
    if (segs.empty()) fail("extrude: empty profile");
    if (std::abs(distance) < 1e-9) fail("extrude: zero distance");
    gp_Dir n = D(normal);
    gp_Ax3 ax(P(origin), n, D(u_axis));
    gp_Pln pln(ax);
    const gp_XYZ o = ax.Location().XYZ(), ux = ax.XDirection().XYZ(), vy = ax.YDirection().XYZ();
    auto to3d = [&](double x, double y) { return gp_Pnt(o + ux * x + vy * y); };

    // Group segments into loops, preserving order.
    std::vector<uint32_t> loop_order;
    std::map<uint32_t, std::vector<const ProfileSeg*>> loops;
    for (const ProfileSeg& sg : segs) {
      if (!loops.count(sg.loop_id)) loop_order.push_back(sg.loop_id);
      loops[sg.loop_id].push_back(&sg);
    }

    std::vector<std::pair<std::string, TopoDS_Edge>> tagged;
    std::vector<TopoDS_Wire> wires;
    for (uint32_t lid : loop_order) {
      const auto& L = loops[lid];
      TopoDS_Wire w;
      double signed_area = 0;
      if (L.size() == 1 && L[0]->kind == 1) {
        const ProfileSeg& c = *L[0];
        if (c.x1 <= 0) fail("extrude: circle radius must be positive");
        gp_Circ circ(gp_Ax2(to3d(c.x0, c.y0), n, ax.XDirection()), c.x1);
        TopoDS_Edge e = BRepBuilderAPI_MakeEdge(circ).Edge();
        w = BRepBuilderAPI_MakeWire(e).Wire();
        tagged.emplace_back(std::string(c.tag), e);
        signed_area = 1;  // counter-clockwise about the normal
      } else {
        // Closed polyline: shared vertices so MakeWire never copies edges
        // (a copied edge would break the tag -> edge mapping).
        std::vector<TopoDS_Vertex> vs;
        for (size_t i = 0; i < L.size(); ++i) {
          const ProfileSeg& sg = *L[i];
          if (sg.kind != 0) fail("extrude: a circle must be a loop of its own");
          const ProfileSeg& nx = *L[(i + 1) % L.size()];
          if (std::hypot(sg.x1 - nx.x0, sg.y1 - nx.y0) > 1e-9)
            fail("extrude: profile loop is not closed/connected");
          signed_area += sg.x0 * sg.y1 - sg.x1 * sg.y0;
          vs.push_back(BRepBuilderAPI_MakeVertex(to3d(sg.x0, sg.y0)).Vertex());
        }
        if (L.size() < 3) fail("extrude: polyline loop needs at least 3 segments");
        BRepBuilderAPI_MakeWire mw;
        for (size_t i = 0; i < L.size(); ++i) {
          TopoDS_Edge e = BRepBuilderAPI_MakeEdge(vs[i], vs[(i + 1) % vs.size()]).Edge();
          mw.Add(e);
          tagged.emplace_back(std::string(L[i]->tag), e);
        }
        if (!mw.IsDone()) fail("extrude: could not build wire");
        w = mw.Wire();
      }
      bool outer = wires.empty();
      // outer boundary counter-clockwise about the normal, holes clockwise
      if ((outer && signed_area < 0) || (!outer && signed_area > 0)) w = TopoDS::Wire(w.Reversed());
      wires.push_back(w);
    }

    BRepBuilderAPI_MakeFace mf(pln, wires[0], true);
    for (size_t i = 1; i < wires.size(); ++i) mf.Add(wires[i]);
    if (!mf.IsDone()) fail("extrude: could not build profile face");
    TopoDS_Face face = mf.Face();
    {
      TopTools_IndexedMapOfShape fe;
      TopExp::MapShapes(face, TopAbs_EDGE, fe);
      for (auto& te : tagged)
        if (fe.FindIndex(te.second) == 0)
          notes.push_back(rust::String("profile edge '" + te.first + "' not found in profile face"));
    }

    BRepPrimAPI_MakePrism mp(face, gp_Vec(n) * distance, /*Copy=*/false, /*Canonize=*/true);
    mp.Build();
    if (!mp.IsDone()) fail("extrude: BRepPrimAPI_MakePrism failed");
    auto s = std::make_unique<Shape>(mp.Shape());

    std::vector<uint32_t> start, end;
    indices_of(mp.FirstShape(), TopAbs_FACE, s->faces, start);
    indices_of(mp.LastShape(), TopAbs_FACE, s->faces, end);
    out_named.push_back(named("start", start));
    out_named.push_back(named("end", end));

    // Generated(edge) -> side faces, grouped by tag (several edges may share
    // one tag, e.g. an entity split into segments).
    std::map<std::string, std::vector<uint32_t>> by_tag;
    std::vector<std::string> tag_order;
    for (auto& te : tagged) {
      TopTools_ListOfShape gen = mp.Generated(te.second);
      std::vector<uint32_t> fs;
      uint32_t lost = 0;
      for (TopTools_ListIteratorOfListOfShape it(gen); it.More(); it.Next())
        lost += indices_of(it.Value(), TopAbs_FACE, s->faces, fs);
      if (gen.IsEmpty()) notes.push_back(rust::String("Generated(edge '" + te.first + "') is empty"));
      if (lost) notes.push_back(rust::String("Generated(edge '" + te.first + "') has faces not in result"));
      if (!by_tag.count(te.first)) tag_order.push_back(te.first);
      auto& v = by_tag[te.first];
      v.insert(v.end(), fs.begin(), fs.end());
    }
    for (auto& t : tag_order) out_named.push_back(named(t.c_str(), by_tag[t]));

    // Spike instrumentation: what does MakePrism report for vertices?
    {
      TopTools_IndexedMapOfShape pv;
      TopExp::MapShapes(face, TopAbs_VERTEX, pv);
      int gen_edges = 0;
      for (int i = 1; i <= pv.Extent(); ++i) {
        TopTools_ListOfShape gen = mp.Generated(pv(i));
        for (TopTools_ListIteratorOfListOfShape it(gen); it.More(); it.Next())
          if (it.Value().ShapeType() == TopAbs_EDGE) ++gen_edges;
      }
      notes.push_back(rust::String("MakePrism: " + std::to_string(pv.Extent()) + " profile vertices generated " +
                                   std::to_string(gen_edges) + " edges"));
      TopTools_ListOfShape gface = mp.Generated(face);
      std::string types;
      for (TopTools_ListIteratorOfListOfShape it(gface); it.More(); it.Next())
        types += std::to_string(int(it.Value().ShapeType())) + " ";
      notes.push_back(rust::String("MakePrism: Generated(profile face) shape types: " + types));
    }
    return s;
  });
}

// ---------------------------------------------------------------------------
// booleans, fillet, shell

std::unique_ptr<Shape> boolean_op(uint8_t op, const Shape& a, const Shape& b, rust::Vec<SubHist>& hist) {
  return guarded("boolean", [&]() -> std::unique_ptr<Shape> {
    std::unique_ptr<BRepAlgoAPI_BooleanOperation> mk;
    switch (op) {
      case 0: mk.reset(new BRepAlgoAPI_Fuse(a.shape, b.shape)); break;
      case 1: mk.reset(new BRepAlgoAPI_Cut(a.shape, b.shape)); break;
      case 2: mk.reset(new BRepAlgoAPI_Common(a.shape, b.shape)); break;
      default: fail("boolean: unknown op");
    }
    if (!mk->IsDone() || mk->HasErrors()) fail("boolean failed: " + algo_errors(*mk));
    auto s = std::make_unique<Shape>(mk->Shape());
    collect_history(*mk, a, 0, *s, hist);
    collect_history(*mk, b, 1, *s, hist);
    return s;
  });
}

std::unique_ptr<Shape> fillet(const Shape& s, rust::Slice<const uint32_t> edges, double radius,
                              rust::Vec<SubHist>& hist) {
  return guarded("fillet", [&] {
    if (radius <= 0) fail("fillet: radius must be positive");
    if (edges.empty()) fail("fillet: no edges");
    BRepFilletAPI_MakeFillet mk(s.shape);
    for (uint32_t e : edges) {
      if (int(e) >= s.edges.Extent()) fail("fillet: edge index out of range");
      mk.Add(radius, TopoDS::Edge(s.edges(int(e) + 1)));
    }
    mk.Build();
    if (!mk.IsDone()) fail("fillet failed (BRepFilletAPI_MakeFillet not done; radius too large?)");
    auto out = std::make_unique<Shape>(mk.Shape());
    collect_history(mk, s, 0, *out, hist);
    return out;
  });
}

std::unique_ptr<Shape> shell(const Shape& s, rust::Slice<const uint32_t> remove_faces, double thickness,
                             rust::Vec<SubHist>& hist) {
  return guarded("shell", [&] {
    if (thickness <= 0) fail("shell: thickness must be positive");
    TopTools_ListOfShape rm;
    for (uint32_t f : remove_faces) {
      if (int(f) >= s.faces.Extent()) fail("shell: face index out of range");
      rm.Append(s.faces(int(f) + 1));
    }
    BRepOffsetAPI_MakeThickSolid mk;
    mk.MakeThickSolidByJoin(s.shape, rm, -thickness, 1e-3, BRepOffset_Skin, false, false, GeomAbs_Arc);
    mk.Build();
    if (!mk.IsDone()) fail("shell failed (BRepOffsetAPI_MakeThickSolid not done)");
    auto out = std::make_unique<Shape>(mk.Shape());
    collect_history(mk, s, 0, *out, hist);
    return out;
  });
}

// ---------------------------------------------------------------------------
// queries

uint32_t face_count(const Shape& s) { return uint32_t(s.faces.Extent()); }
uint32_t edge_count(const Shape& s) { return uint32_t(s.edges.Extent()); }

rust::Vec<FaceInfo> face_infos(const Shape& s) {
  rust::Vec<FaceInfo> v;
  for (int i = 1; i <= s.faces.Extent(); ++i) v.push_back(face_info(TopoDS::Face(s.faces(i))));
  return v;
}

rust::Vec<EdgeInfo> edge_infos(const Shape& s) {
  rust::Vec<EdgeInfo> v;
  for (int i = 1; i <= s.edges.Extent(); ++i) {
    const TopoDS_Edge& e = TopoDS::Edge(s.edges(i));
    EdgeInfo ei;
    if (BRep_Tool::Degenerated(e)) {
      ei.curve = -1;
      ei.p0 = ei.p1 = ei.mid = V3{};
      ei.length = 0;
      v.push_back(ei);
      continue;
    }
    BRepAdaptor_Curve c(e);
    ei.curve = int(c.GetType());
    double a = c.FirstParameter(), b = c.LastParameter();
    ei.p0 = toV3(c.Value(a).XYZ());
    ei.p1 = toV3(c.Value(b).XYZ());
    ei.mid = toV3(c.Value(0.5 * (a + b)).XYZ());
    GProp_GProps props;
    BRepGProp::LinearProperties(e, props);
    ei.length = props.Mass();
    v.push_back(ei);
  }
  return v;
}

rust::Vec<uint32_t> face_edges(const Shape& s, uint32_t face) {
  if (int(face) >= s.faces.Extent()) throw std::out_of_range("face index out of range");
  std::vector<uint32_t> idx;
  indices_of(s.faces(int(face) + 1), TopAbs_EDGE, s.edges, idx);
  rust::Vec<uint32_t> v;
  push_sorted_unique(v, idx);
  return v;
}

uint32_t solid_count(const Shape& s) {
  uint32_t n = 0;
  for (TopExp_Explorer ex(s.shape, TopAbs_SOLID); ex.More(); ex.Next()) ++n;
  return n;
}

double volume(const Shape& s) {
  GProp_GProps props;
  BRepGProp::VolumeProperties(s.shape, props);
  return props.Mass();
}

bool is_valid(const Shape& s) { return BRepCheck_Analyzer(s.shape).IsValid(); }

void tessellate(const Shape& s, double lin_defl, double ang_defl, MeshOut& out) {
  guarded("tessellate", [&] {
    // NB: BRepMesh stores the triangulation on the (shared) TShape of each
    // face, i.e. it mutates faces that may also belong to earlier shapes.
    BRepMesh_IncrementalMesh mesh(s.shape, lin_defl, false, ang_defl, true);
    if (!mesh.IsDone()) fail("tessellate: BRepMesh failed");
    for (int fi = 1; fi <= s.faces.Extent(); ++fi) {
      const TopoDS_Face& f = TopoDS::Face(s.faces(fi));
      TopLoc_Location loc;
      Handle(Poly_Triangulation) tri = BRep_Tool::Triangulation(f, loc);
      if (tri.IsNull()) fail("tessellate: face " + std::to_string(fi - 1) + " has no triangulation");
      const gp_Trsf tr = loc.Transformation();
      const uint32_t base = uint32_t(out.positions.size() / 3);
      for (int k = 1; k <= tri->NbNodes(); ++k) {
        gp_Pnt p = tri->Node(k).Transformed(tr);
        out.positions.push_back(p.X());
        out.positions.push_back(p.Y());
        out.positions.push_back(p.Z());
      }
      const bool rev = f.Orientation() == TopAbs_REVERSED;
      for (int k = 1; k <= tri->NbTriangles(); ++k) {
        int a, b, c;
        tri->Triangle(k).Get(a, b, c);
        if (rev) std::swap(b, c);
        out.indices.push_back(base + uint32_t(a - 1));
        out.indices.push_back(base + uint32_t(b - 1));
        out.indices.push_back(base + uint32_t(c - 1));
        out.face_of_tri.push_back(uint32_t(fi - 1));
      }
    }
    return 0;
  });
}

}  // namespace makeshift
