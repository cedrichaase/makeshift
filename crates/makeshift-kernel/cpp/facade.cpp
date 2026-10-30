// makeshift OCCT facade implementation. See facade.h.
#include "facade.h"

#include "makeshift-kernel/src/ffi.rs.h"

#include <algorithm>
#include <cmath>
#include <map>
#include <sstream>
#include <stdexcept>
#include <string>
#include <unordered_map>
#include <vector>

#include <BRepAdaptor_Curve.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <APIHeaderSection_MakeHeader.hxx>
#include <DESTEP_Parameters.hxx>
#include <STEPControl_Writer.hxx>
#include <StepData_StepModel.hxx>
#include <StepBasic_Product.hxx>
#include <Message_Messenger.hxx>
#include <Transfer_FinderProcess.hxx>
#include <XSControl_TransferWriter.hxx>
#include <XSControl_WorkSession.hxx>
#include <TCollection_HAsciiString.hxx>
#include <GCPnts_TangentialDeflection.hxx>
#include <BRepBuilderAPI_Copy.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepBuilderAPI_GTransform.hxx>
#include <gp_GTrsf.hxx>
#include <BRepFilletAPI_MakeChamfer.hxx>
#include <BRepPrimAPI_MakeRevol.hxx>
#include <BRepPrimAPI_MakeSphere.hxx>
#include <BRepTools.hxx>
#include <BRepTools_History.hxx>
#include <BRep_Builder.hxx>
#include <GC_MakeArcOfCircle.hxx>
#include <Geom_BezierCurve.hxx>
#include <TColgp_Array1OfPnt.hxx>
#include <Geom_TrimmedCurve.hxx>
#include <LocOpe_DPrism.hxx>
#include <ShapeUpgrade_UnifySameDomain.hxx>
#include <TopoDS_Compound.hxx>
#include <TopoDS_Iterator.hxx>
#include <gp_Ax1.hxx>
#include <gp_Trsf.hxx>
#include <set>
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
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepGProp_Face.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepOffsetAPI_MakeOffsetShape.hxx>
#include <BRepOffsetAPI_MakeThickSolid.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <BRep_Tool.hxx>
#include <Bnd_Box.hxx>
#include <GProp_GProps.hxx>
#include <Message_ProgressIndicator.hxx>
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
template <class M>
void collect_history(M& mk, const Shape& in, uint8_t operand, const Shape& out,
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

// Progress indicator that only answers UserBreak, from the Rust `Cancel`.
class CancelIndicator : public Message_ProgressIndicator {
 public:
  explicit CancelIndicator(const Cancel& c) : cancel_(c) {}
  Standard_Boolean UserBreak() override { return cancel_.is_cancelled(); }
  void Show(const Message_ProgressScope&, const Standard_Boolean) override {}

 private:
  const Cancel& cancel_;
};

// Fail with "cancelled" if the op stopped because it was cancelled.
void fail_if_cancelled(const Cancel& c) {
  if (c.is_cancelled()) fail("cancelled");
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

std::unique_ptr<Shape> boolean_op(uint8_t op, const Shape& a, const Shape& b, rust::Vec<SubHist>& hist,
                                  const Cancel& cancel) {
  return guarded("boolean", [&]() -> std::unique_ptr<Shape> {
    std::unique_ptr<BRepAlgoAPI_BooleanOperation> mk;
    switch (op) {
      case 0: mk.reset(new BRepAlgoAPI_Fuse()); break;
      case 1: mk.reset(new BRepAlgoAPI_Cut()); break;
      case 2: mk.reset(new BRepAlgoAPI_Common()); break;
      default: fail("boolean: unknown op");
    }
    TopTools_ListOfShape args, tools;
    args.Append(a.shape);
    tools.Append(b.shape);
    mk->SetArguments(args);
    mk->SetTools(tools);
    // Most pairs of sub-shapes are far apart (a feature touches a small
    // part of the body); oriented boxes reject more of them up front.
    mk->SetUseOBB(true);
    Handle(CancelIndicator) progress = new CancelIndicator(cancel);
    mk->Build(progress->Start());
    fail_if_cancelled(cancel);
    if (!mk->IsDone() || mk->HasErrors()) fail("boolean failed: " + algo_errors(*mk));
    auto s = std::make_unique<Shape>(mk->Shape());
    collect_history(*mk, a, 0, *s, hist);
    collect_history(*mk, b, 1, *s, hist);
    return s;
  });
}

std::unique_ptr<Shape> fillet(const Shape& s, rust::Slice<const uint32_t> edges, double radius,
                              rust::Vec<SubHist>& hist, const Cancel& cancel) {
  return guarded("fillet", [&] {
    if (radius <= 0) fail("fillet: radius must be positive");
    if (edges.empty()) fail("fillet: no edges");
    BRepFilletAPI_MakeFillet mk(s.shape);
    for (uint32_t e : edges) {
      if (int(e) >= s.edges.Extent()) fail("fillet: edge index out of range");
      mk.Add(radius, TopoDS::Edge(s.edges(int(e) + 1)));
    }
    Handle(CancelIndicator) progress = new CancelIndicator(cancel);
    mk.Build(progress->Start());
    fail_if_cancelled(cancel);
    if (!mk.IsDone()) fail("fillet failed (BRepFilletAPI_MakeFillet not done; radius too large?)");
    auto out = std::make_unique<Shape>(mk.Shape());
    collect_history(mk, s, 0, *out, hist);
    return out;
  });
}

std::unique_ptr<Shape> shell(const Shape& s, rust::Slice<const uint32_t> remove_faces, double thickness,
                             rust::Vec<SubHist>& hist, const Cancel& cancel) {
  return guarded("shell", [&] {
    if (thickness <= 0) fail("shell: thickness must be positive");
    TopTools_ListOfShape rm;
    for (uint32_t f : remove_faces) {
      if (int(f) >= s.faces.Extent()) fail("shell: face index out of range");
      rm.Append(s.faces(int(f) + 1));
    }
    Handle(CancelIndicator) progress = new CancelIndicator(cancel);
    if (rm.IsEmpty()) {
      // nothing open: a closed hollow, the solid minus its inward offset
      // (MakeThickSolid with no face to remove returns the solid as is)
      BRepOffsetAPI_MakeOffsetShape off;
      off.PerformByJoin(s.shape, -thickness, 1e-3, BRepOffset_Skin, false, false, GeomAbs_Arc, false,
                        progress->Start());
      fail_if_cancelled(cancel);
      if (!off.IsDone()) fail("shell failed (the inward offset is not done)");
      BRepAlgoAPI_Cut cut;
      TopTools_ListOfShape args, tools;
      args.Append(s.shape);
      tools.Append(off.Shape());
      cut.SetArguments(args);
      cut.SetTools(tools);
      cut.Build();
      if (!cut.IsDone() || cut.HasErrors()) fail("shell failed: " + algo_errors(cut));
      auto out = std::make_unique<Shape>(cut.Shape());
      collect_history(cut, s, 0, *out, hist);
      return out;
    }
    BRepOffsetAPI_MakeThickSolid mk;
    mk.MakeThickSolidByJoin(s.shape, rm, -thickness, 1e-3, BRepOffset_Skin, false, false, GeomAbs_Arc, false,
                            progress->Start());
    fail_if_cancelled(cancel);
    mk.Build();
    if (!mk.IsDone()) fail("shell failed (BRepOffsetAPI_MakeThickSolid not done)");
    auto out = std::make_unique<Shape>(mk.Shape());
    collect_history(mk, s, 0, *out, hist);
    return out;
  });
}

// ---------------------------------------------------------------------------
// general profiles (lines, arcs, Béziers, circles; region programs)

namespace {

// Edges of a profile with the generator tags they carry. One edge can carry
// several tags (two coincident entity edges merged by a union).
struct TagMap {
  TopTools_IndexedMapOfShape edges;
  std::vector<std::set<std::string>> tags;
  void add(const TopoDS_Shape& e, const std::set<std::string>& t) {
    int i = edges.FindIndex(e);
    if (i == 0) {
      i = edges.Add(e);
      tags.emplace_back();
    }
    tags[size_t(i - 1)].insert(t.begin(), t.end());
  }
  void merge(const TagMap& o) {
    for (int i = 1; i <= o.edges.Extent(); ++i) add(o.edges(i), o.tags[size_t(i - 1)]);
  }
};

// Carry tags through an op: Modified() results inherit the input's tags;
// an unmodified edge that is still present keeps them.
template <class M>
TagMap propagate(M& mk, const TagMap& in, const TopoDS_Shape& result) {
  TopTools_IndexedMapOfShape res;
  TopExp::MapShapes(result, TopAbs_EDGE, res);
  TagMap out;
  for (int i = 1; i <= in.edges.Extent(); ++i) {
    const TopoDS_Shape& e = in.edges(i);
    const std::set<std::string> t = in.tags[size_t(i - 1)];
    bool any = false;
    TopTools_ListOfShape mod = mk.Modified(e);
    for (TopTools_ListIteratorOfListOfShape it(mod); it.More(); it.Next()) {
      std::vector<TopoDS_Shape> subs;
      if (it.Value().ShapeType() == TopAbs_EDGE)
        subs.push_back(it.Value());
      else
        for (TopExp_Explorer ex(it.Value(), TopAbs_EDGE); ex.More(); ex.Next()) subs.push_back(ex.Current());
      for (auto& sub : subs)
        if (res.Contains(sub)) {
          out.add(sub, t);
          any = true;
        }
    }
    if (!any && res.Contains(e)) out.add(e, t);
  }
  return out;
}

struct UsdHistory {
  Handle(BRepTools_History) h;
  bool IsDeleted(const TopoDS_Shape& s) { return h->IsRemoved(s); }
  const TopTools_ListOfShape& Modified(const TopoDS_Shape& s) { return h->Modified(s); }
  const TopTools_ListOfShape& Generated(const TopoDS_Shape& s) { return h->Generated(s); }
};

struct BuiltProfile {
  TopoDS_Shape shape;  // a face, or a compound of faces
  TagMap tags;
};

TopoDS_Face loop_face(const gp_Ax3& ax, const std::vector<const Seg2*>& L, TagMap& tm) {
  gp_Pln pln(ax);
  const gp_XYZ o = ax.Location().XYZ(), ux = ax.XDirection().XYZ(), vy = ax.YDirection().XYZ();
  auto to3d = [&](double x, double y) { return gp_Pnt(o + ux * x + vy * y); };
  TopoDS_Wire w;
  if (L.size() == 1 && L[0]->kind == 1) {
    const Seg2& c = *L[0];
    if (c.x1 <= 1e-9) fail("profile: circle radius must be positive");
    gp_Circ circ(gp_Ax2(to3d(c.x0, c.y0), ax.Direction(), ax.XDirection()), c.x1);
    TopoDS_Edge e = BRepBuilderAPI_MakeEdge(circ).Edge();
    w = BRepBuilderAPI_MakeWire(e).Wire();
    tm.add(e, {std::string(c.tag)});
  } else {
    if (L.empty()) fail("profile: empty loop");
    std::vector<TopoDS_Vertex> vs;
    for (size_t i = 0; i < L.size(); ++i) {
      const Seg2& sg = *L[i];
      if (sg.kind == 1) fail("profile: a circle must be a loop of its own");
      const Seg2& nx = *L[(i + 1) % L.size()];
      if (std::hypot(sg.x1 - nx.x0, sg.y1 - nx.y0) > 1e-7) fail("profile: loop is not closed");
      vs.push_back(BRepBuilderAPI_MakeVertex(to3d(sg.x0, sg.y0)).Vertex());
    }
    BRepBuilderAPI_MakeWire mw;
    for (size_t i = 0; i < L.size(); ++i) {
      const Seg2& sg = *L[i];
      const TopoDS_Vertex& va = vs[i];
      const TopoDS_Vertex& vb = vs[(i + 1) % vs.size()];
      TopoDS_Edge e;
      if (sg.kind == 0) {
        if (std::hypot(sg.x1 - sg.x0, sg.y1 - sg.y0) < 1e-9) fail("profile: zero-length segment");
        e = BRepBuilderAPI_MakeEdge(va, vb).Edge();
      } else if (sg.kind == 3) {
        TColgp_Array1OfPnt poles(1, 4);
        poles(1) = to3d(sg.x0, sg.y0);
        poles(2) = to3d(sg.xm, sg.ym);
        poles(3) = to3d(sg.xc, sg.yc);
        poles(4) = to3d(sg.x1, sg.y1);
        Handle(Geom_BezierCurve) bz = new Geom_BezierCurve(poles);
        BRepBuilderAPI_MakeEdge me(bz, va, vb);
        if (!me.IsDone()) fail("profile: could not build curve edge");
        e = me.Edge();
      } else {
        GC_MakeArcOfCircle arc(to3d(sg.x0, sg.y0), to3d(sg.xm, sg.ym), to3d(sg.x1, sg.y1));
        if (!arc.IsDone()) fail("profile: degenerate arc");
        BRepBuilderAPI_MakeEdge me(arc.Value(), va, vb);
        if (!me.IsDone()) fail("profile: could not build arc edge");
        e = me.Edge();
      }
      mw.Add(e);
      if (!mw.IsDone()) fail("profile: could not build wire (self-intersecting or disconnected loop?)");
      tm.add(e, {std::string(sg.tag)});
    }
    w = mw.Wire();
  }
  BRepBuilderAPI_MakeFace mf(pln, w, true);
  if (!mf.IsDone()) fail("profile: could not build a face from a loop");
  return mf.Face();
}

BuiltProfile build_profile(const gp_Ax3& ax, rust::Slice<const Seg2> segs, rust::Slice<const RegionOp> program) {
  std::map<uint32_t, std::vector<const Seg2*>> loops;
  for (const Seg2& sg : segs) loops[sg.loop_id].push_back(&sg);
  if (program.empty()) fail("profile: empty region program");
  std::vector<BuiltProfile> stack;
  bool did_boolean = false;
  for (const RegionOp& op : program) {
    if (op.op == 0) {
      auto it = loops.find(op.arg);
      if (it == loops.end()) fail("profile: unknown loop");
      BuiltProfile b;
      b.shape = loop_face(ax, it->second, b.tags);
      stack.push_back(std::move(b));
      continue;
    }
    if (stack.size() < 2) fail("profile: malformed region program");
    BuiltProfile rhs = std::move(stack.back());
    stack.pop_back();
    BuiltProfile lhs = std::move(stack.back());
    stack.pop_back();
    if (op.op == 4) {
      // disjoint regions: a compound, no boolean needed
      BRep_Builder bb;
      TopoDS_Compound comp;
      bb.MakeCompound(comp);
      for (const BuiltProfile* p : {&lhs, &rhs}) {
        if (p->shape.ShapeType() == TopAbs_COMPOUND)
          for (TopoDS_Iterator it(p->shape); it.More(); it.Next()) bb.Add(comp, it.Value());
        else
          bb.Add(comp, p->shape);
      }
      BuiltProfile r;
      r.shape = comp;
      r.tags = lhs.tags;
      r.tags.merge(rhs.tags);
      stack.push_back(std::move(r));
      continue;
    }
    std::unique_ptr<BRepAlgoAPI_BooleanOperation> mk;
    switch (op.op) {
      case 1: mk.reset(new BRepAlgoAPI_Fuse(lhs.shape, rhs.shape)); break;
      case 2: mk.reset(new BRepAlgoAPI_Cut(lhs.shape, rhs.shape)); break;
      case 3: mk.reset(new BRepAlgoAPI_Common(lhs.shape, rhs.shape)); break;
      default: fail("profile: unknown region op");
    }
    if (!mk->IsDone() || mk->HasErrors()) fail("profile: region boolean failed: " + algo_errors(*mk));
    BuiltProfile r;
    r.shape = mk->Shape();
    TagMap all = lhs.tags;
    all.merge(rhs.tags);
    r.tags = propagate(*mk, all, r.shape);
    stack.push_back(std::move(r));
    did_boolean = true;
  }
  if (stack.size() != 1) fail("profile: malformed region program");
  BuiltProfile out = std::move(stack.back());
  if (did_boolean) {
    ShapeUpgrade_UnifySameDomain usd(out.shape, true, true, false);
    usd.Build();
    UsdHistory h{usd.History()};
    TopoDS_Shape s = usd.Shape();
    out.tags = propagate(h, out.tags, s);
    out.shape = s;
  }
  int nf = 0;
  for (TopExp_Explorer ex(out.shape, TopAbs_FACE); ex.More(); ex.Next()) ++nf;
  if (nf == 0) fail("profile is empty (no closed region is material)");
  if (nf == 1) {
    TopExp_Explorer ex(out.shape, TopAbs_FACE);
    out.shape = ex.Current();
  }
  return out;
}

gp_Ax3 sketch_axes(V3 origin, V3 normal, V3 u_axis) { return gp_Ax3(P(origin), D(normal), D(u_axis)); }

// Generated faces grouped by tag, in first-seen order.
template <class F>
void named_by_tag(const TagMap& tm, const Shape& s, F&& generated, rust::Vec<NamedFaces>& out_named) {
  std::map<std::string, std::vector<uint32_t>> by_tag;
  std::vector<std::string> order;
  for (int i = 1; i <= tm.edges.Extent(); ++i) {
    std::vector<uint32_t> fs;
    TopTools_ListOfShape gen = generated(tm.edges(i));
    for (TopTools_ListIteratorOfListOfShape it(gen); it.More(); it.Next())
      indices_of(it.Value(), TopAbs_FACE, s.faces, fs);
    for (const auto& t : tm.tags[size_t(i - 1)]) {
      if (!by_tag.count(t)) order.push_back(t);
      auto& v = by_tag[t];
      v.insert(v.end(), fs.begin(), fs.end());
    }
  }
  for (auto& t : order) out_named.push_back(named(t.c_str(), by_tag[t]));
}

std::vector<TopoDS_Face> faces_of(const TopoDS_Shape& s) {
  std::vector<TopoDS_Face> v;
  for (TopExp_Explorer ex(s, TopAbs_FACE); ex.More(); ex.Next()) v.push_back(TopoDS::Face(ex.Current()));
  return v;
}

// Drafted prisms of each face; positive draft tapers inwards as it grows.
TopoDS_Shape draft_prism(const std::vector<TopoDS_Face>& faces, double distance, double draft,
                         std::vector<std::unique_ptr<LocOpe_DPrism>>& keep) {
  BRep_Builder bb;
  TopoDS_Compound comp;
  bb.MakeCompound(comp);
  for (const auto& f : faces) {
    // LocOpe_DPrism measures its height along the slanted side.
    keep.emplace_back(new LocOpe_DPrism(f, distance / std::cos(draft), draft));
    if (!keep.back()->IsDone()) fail("draft extrude failed (LocOpe_DPrism)");
    bb.Add(comp, keep.back()->Shape());
  }
  if (faces.size() == 1) return keep.back()->Shape();
  return comp;
}

// Prism or drafted prism of `prof`, with start/end/tag names.
std::unique_ptr<Shape> sweep_profile(const TopoDS_Shape& prof, const TagMap& tags, const gp_Vec& dir,
                                     double distance, double draft, rust::Vec<NamedFaces>& out_named) {
  if (std::abs(draft) < 1e-12) {
    BRepPrimAPI_MakePrism mp(prof, dir * distance, false, true);
    mp.Build();
    if (!mp.IsDone()) fail("extrude: BRepPrimAPI_MakePrism failed");
    auto s = std::make_unique<Shape>(mp.Shape());
    std::vector<uint32_t> start, end;
    indices_of(mp.FirstShape(), TopAbs_FACE, s->faces, start);
    indices_of(mp.LastShape(), TopAbs_FACE, s->faces, end);
    out_named.push_back(named("start", start));
    out_named.push_back(named("end", end));
    named_by_tag(tags, *s, [&](const TopoDS_Shape& e) { return mp.Generated(e); }, out_named);
    return s;
  }
  std::vector<std::unique_ptr<LocOpe_DPrism>> keep;
  // LocOpe_DPrism's angle is relative to the face normal, not to the
  // direction of growth: going backwards (negative distance) it would
  // flare where the spec says taper, so flip it.
  TopoDS_Shape res = draft_prism(faces_of(prof), distance, distance < 0 ? -draft : draft, keep);
  auto s = std::make_unique<Shape>(res);
  std::vector<uint32_t> start, end;
  for (auto& dp : keep) {
    indices_of(dp->FirstShape(), TopAbs_FACE, s->faces, start);
    indices_of(dp->LastShape(), TopAbs_FACE, s->faces, end);
  }
  out_named.push_back(named("start", start));
  out_named.push_back(named("end", end));
  named_by_tag(tags, *s,
               [&](const TopoDS_Shape& e) {
                 TopTools_ListOfShape acc;
                 for (auto& dp : keep)
                   for (TopTools_ListIteratorOfListOfShape it(dp->Shapes(e)); it.More(); it.Next())
                     acc.Append(it.Value());
                 return acc;
               },
               out_named);
  return s;
}

// BRepPrimAPI_MakeRevol (OCCT 7.9) reports no Generated() face for a
// profile segment perpendicular to the axis: the swept surface becomes a
// plane and its history entry is lost. Find the face by geometry instead:
// the segment's midpoint, revolved by half the sweep, lies inside the face
// it generated and on no other face.
TopTools_ListOfShape revolved_faces_at(const Shape& s, const TopoDS_Edge& e, const gp_Ax1& axis, double sweep) {
  TopTools_ListOfShape out;
  if (BRep_Tool::Degenerated(e)) return out;
  BRepAdaptor_Curve c(e);
  gp_Pnt p = c.Value(0.5 * (c.FirstParameter() + c.LastParameter())).Rotated(axis, 0.5 * sweep);
  TopoDS_Vertex v = BRepBuilderAPI_MakeVertex(p).Vertex();
  for (int i = 1; i <= s.faces.Extent(); ++i) {
    BRepExtrema_DistShapeShape d(v, s.faces(i));
    if (d.IsDone() && d.Value() < 1e-6) out.Append(s.faces(i));
  }
  return out;
}

}  // namespace

std::unique_ptr<Shape> extrude_profile(V3 origin, V3 normal, V3 u_axis, rust::Slice<const Seg2> segs,
                                       rust::Slice<const RegionOp> program, double distance, double draft,
                                       rust::Vec<NamedFaces>& out_named, rust::Vec<rust::String>& notes) {
  return guarded("extrude", [&] {
    (void)notes;
    if (std::abs(distance) < 1e-9) fail("extrude: zero distance");
    gp_Ax3 ax = sketch_axes(origin, normal, u_axis);
    BuiltProfile prof = build_profile(ax, segs, program);
    return sweep_profile(prof.shape, prof.tags, gp_Vec(ax.Direction()), distance, draft, out_named);
  });
}

std::unique_ptr<Shape> revolve_profile(V3 origin, V3 normal, V3 u_axis, rust::Slice<const Seg2> segs,
                                       rust::Slice<const RegionOp> program, V3 axis_origin, V3 axis_dir,
                                       double angle, rust::Vec<NamedFaces>& out_named,
                                       rust::Vec<rust::String>& notes) {
  return guarded("revolve", [&] {
    (void)notes;
    gp_Ax3 ax = sketch_axes(origin, normal, u_axis);
    BuiltProfile prof = build_profile(ax, segs, program);
    const gp_XYZ o = ax.Location().XYZ(), ux = ax.XDirection().XYZ(), vy = ax.YDirection().XYZ();
    gp_Pnt ap(o + ux * axis_origin.x + vy * axis_origin.y);
    gp_XYZ ad = ux * axis_dir.x + vy * axis_dir.y;
    if (ad.Modulus() < 1e-12) fail("revolve: zero axis");
    const bool full = std::abs(angle) >= 2 * M_PI - 1e-9;
    BRepPrimAPI_MakeRevol mr(prof.shape, gp_Ax1(ap, gp_Dir(ad)), full ? 2 * M_PI : angle, false);
    mr.Build();
    if (!mr.IsDone()) fail("revolve: BRepPrimAPI_MakeRevol failed");
    auto s = std::make_unique<Shape>(mr.Shape());
    if (!full) {
      std::vector<uint32_t> start, end;
      indices_of(mr.FirstShape(), TopAbs_FACE, s->faces, start);
      indices_of(mr.LastShape(), TopAbs_FACE, s->faces, end);
      out_named.push_back(named("start", start));
      out_named.push_back(named("end", end));
    }
    const gp_Ax1 axis(ap, gp_Dir(ad));
    const double sweep = full ? 2 * M_PI : angle;
    named_by_tag(prof.tags, *s,
                 [&](const TopoDS_Shape& e) {
                   TopTools_ListOfShape g = mr.Generated(e);
                   if (g.IsEmpty()) g = revolved_faces_at(*s, TopoDS::Edge(e), axis, sweep);
                   return g;
                 },
                 out_named);
    return s;
  });
}

std::unique_ptr<Shape> extrude_faces(const Shape& body, rust::Slice<const uint32_t> faces, double distance,
                                     double draft, rust::Vec<NamedFaces>& out_named) {
  return guarded("extrude", [&]() -> std::unique_ptr<Shape> {
    if (faces.empty()) fail("extrude: no faces");
    if (std::abs(distance) < 1e-9) fail("extrude: zero distance");
    BRep_Builder bb;
    TopoDS_Compound comp;
    bb.MakeCompound(comp);
    gp_Vec dir;
    bool first = true;
    for (uint32_t f : faces) {
      if (int(f) >= body.faces.Extent()) fail("extrude: face index out of range");
      const TopoDS_Face& face = TopoDS::Face(body.faces(int(f) + 1));
      FaceInfo fi = face_info(face);
      if (fi.surface != int(GeomAbs_Plane)) fail("extrude: only planar faces can be extruded");
      gp_Vec n(fi.normal.x, fi.normal.y, fi.normal.z);
      if (first)
        dir = n;
      else if (n.Angle(dir) > 1e-6)
        fail("extrude: faces must be coplanar with the same normal");
      first = false;
      bb.Add(comp, face);
    }
    BRepBuilderAPI_Copy cp(comp);
    TopoDS_Shape copied = cp.Shape();
    // Edge tags: "edge<i>", i = the edge's index in the body.
    TagMap tm;
    for (uint32_t f : faces) {
      for (TopExp_Explorer ex(body.faces(int(f) + 1), TopAbs_EDGE); ex.More(); ex.Next()) {
        int ei = body.edges.FindIndex(ex.Current());
        const TopTools_ListOfShape& m = cp.Modified(ex.Current());
        for (TopTools_ListIteratorOfListOfShape it(m); it.More(); it.Next())
          tm.add(it.Value(), {"edge" + std::to_string(ei - 1)});
      }
    }
    std::vector<TopoDS_Face> fs = faces_of(copied);
    // Faces of a solid are oriented outwards, so the prism direction is the
    // outward normal; LocOpe_DPrism grows along the face's own normal.
    TopoDS_Shape prof = fs.size() == 1 ? TopoDS_Shape(fs[0]) : copied;
    return sweep_profile(prof, tm, dir, distance, draft, out_named);
  });
}

// Revolve planar faces of `body` (copies) about a 3D axis. Names like
// revolve_profile, with `edge<i>` tags as in extrude_faces.
std::unique_ptr<Shape> revolve_faces(const Shape& body, rust::Slice<const uint32_t> faces, V3 axis_origin,
                                     V3 axis_dir, double angle, rust::Vec<NamedFaces>& out_named) {
  return guarded("revolve", [&]() -> std::unique_ptr<Shape> {
    if (faces.empty()) fail("revolve: no faces");
    BRep_Builder bb;
    TopoDS_Compound comp;
    bb.MakeCompound(comp);
    for (uint32_t f : faces) {
      if (int(f) >= body.faces.Extent()) fail("revolve: face index out of range");
      const TopoDS_Face& face = TopoDS::Face(body.faces(int(f) + 1));
      if (face_info(face).surface != int(GeomAbs_Plane)) fail("revolve: only planar faces can be revolved");
      bb.Add(comp, face);
    }
    BRepBuilderAPI_Copy cp(comp);
    TopoDS_Shape copied = cp.Shape();
    TagMap tm;
    for (uint32_t f : faces) {
      for (TopExp_Explorer ex(body.faces(int(f) + 1), TopAbs_EDGE); ex.More(); ex.Next()) {
        int ei = body.edges.FindIndex(ex.Current());
        const TopTools_ListOfShape& m = cp.Modified(ex.Current());
        for (TopTools_ListIteratorOfListOfShape it(m); it.More(); it.Next())
          tm.add(it.Value(), {"edge" + std::to_string(ei - 1)});
      }
    }
    std::vector<TopoDS_Face> fs = faces_of(copied);
    TopoDS_Shape prof = fs.size() == 1 ? TopoDS_Shape(fs[0]) : copied;
    const gp_Ax1 axis(P(axis_origin), D(axis_dir));
    const bool full = std::abs(angle) >= 2 * M_PI - 1e-9;
    const double sweep = full ? 2 * M_PI : angle;
    BRepPrimAPI_MakeRevol mr(prof, axis, sweep, false);
    mr.Build();
    if (!mr.IsDone()) fail("revolve: BRepPrimAPI_MakeRevol failed");
    TopoDS_Shape res = mr.Shape();
    // A face of the body may be oriented either way; keep the solid
    // positive (outward normals) whatever its orientation was.
    {
      GProp_GProps props;
      BRepGProp::VolumeProperties(res, props);
      if (props.Mass() < 0) res.Reverse();
    }
    auto s = std::make_unique<Shape>(res);
    if (!full) {
      std::vector<uint32_t> start, end;
      indices_of(mr.FirstShape(), TopAbs_FACE, s->faces, start);
      indices_of(mr.LastShape(), TopAbs_FACE, s->faces, end);
      out_named.push_back(named("start", start));
      out_named.push_back(named("end", end));
    }
    named_by_tag(tm, *s,
                 [&](const TopoDS_Shape& e) {
                   TopTools_ListOfShape g = mr.Generated(e);
                   if (g.IsEmpty()) g = revolved_faces_at(*s, TopoDS::Edge(e), axis, sweep);
                   return g;
                 },
                 out_named);
    return s;
  });
}

std::unique_ptr<Shape> make_sphere(V3 center, double radius, rust::Vec<NamedFaces>& out_named) {
  return guarded("sphere", [&] {
    if (radius <= 0) fail("sphere: radius must be positive");
    BRepPrimAPI_MakeSphere mk(P(center), radius);
    mk.Build();
    if (!mk.IsDone()) fail("sphere: BRepPrimAPI_MakeSphere failed");
    auto s = std::make_unique<Shape>(mk.Shape());
    std::vector<uint32_t> all;
    for (int i = 1; i <= s->faces.Extent(); ++i) all.push_back(uint32_t(i - 1));
    out_named.push_back(named("surface", all));
    return s;
  });
}

std::unique_ptr<Shape> chamfer(const Shape& s, rust::Slice<const uint32_t> edges, double dist,
                               rust::Vec<SubHist>& hist, const Cancel& cancel) {
  return guarded("chamfer", [&] {
    if (dist <= 0) fail("chamfer: distance must be positive");
    if (edges.empty()) fail("chamfer: no edges");
    BRepFilletAPI_MakeChamfer mk(s.shape);
    for (uint32_t e : edges) {
      if (int(e) >= s.edges.Extent()) fail("chamfer: edge index out of range");
      mk.Add(dist, TopoDS::Edge(s.edges(int(e) + 1)));
    }
    Handle(CancelIndicator) progress = new CancelIndicator(cancel);
    mk.Build(progress->Start());
    fail_if_cancelled(cancel);
    if (!mk.IsDone()) fail("chamfer failed (BRepFilletAPI_MakeChamfer not done; distance too large?)");
    auto out = std::make_unique<Shape>(mk.Shape());
    collect_history(mk, s, 0, *out, hist);
    return out;
  });
}

std::unique_ptr<Shape> transform_shape(const Shape& s, uint8_t kind, V3 a, V3 b, double angle,
                                       rust::Vec<SubHist>& hist) {
  return guarded("transform", [&] {
    // kind 3: scale about `a` by the factors in `b`
    if (kind == 3 && !(b.x == b.y && b.y == b.z)) {
      gp_GTrsf g;
      g.SetValue(1, 1, b.x);
      g.SetValue(2, 2, b.y);
      g.SetValue(3, 3, b.z);
      g.SetTranslationPart(gp_XYZ(a.x * (1 - b.x), a.y * (1 - b.y), a.z * (1 - b.z)));
      BRepBuilderAPI_GTransform mk(s.shape, g, true);
      if (!mk.IsDone()) fail("scale failed");
      auto out = std::make_unique<Shape>(mk.Shape());
      collect_history(mk, s, 0, *out, hist);
      return out;
    }
    gp_Trsf t;
    switch (kind) {
      case 0: t.SetTranslation(gp_Vec(a.x, a.y, a.z)); break;
      case 1: t.SetRotation(gp_Ax1(P(a), D(b)), angle); break;
      case 2: t.SetMirror(gp_Ax2(P(a), D(b))); break;
      case 3: t.SetScale(P(a), b.x); break;
      default: fail("transform: unknown kind");
    }
    BRepBuilderAPI_Transform mk(s.shape, t, true);
    if (!mk.IsDone()) fail("transform failed");
    auto out = std::make_unique<Shape>(mk.Shape());
    collect_history(mk, s, 0, *out, hist);
    return out;
  });
}

std::unique_ptr<Shape> unify(const Shape& s, rust::Vec<SubHist>& hist) {
  return guarded("unify", [&] {
    ShapeUpgrade_UnifySameDomain usd(s.shape, true, true, false);
    usd.Build();
    auto out = std::make_unique<Shape>(usd.Shape());
    UsdHistory h{usd.History()};
    collect_history(h, s, 0, *out, hist);
    return out;
  });
}

std::unique_ptr<ShapeList> new_shape_list() { return std::make_unique<ShapeList>(); }
void shape_list_push(ShapeList& list, const Shape& s) { list.items.push_back(&s); }

std::unique_ptr<Shape> make_compound(const ShapeList& list, rust::Vec<SubHist>& hist) {
  return guarded("compound", [&] {
    BRep_Builder bb;
    TopoDS_Compound comp;
    bb.MakeCompound(comp);
    for (const Shape* p : list.items) bb.Add(comp, p->shape);
    auto out = std::make_unique<Shape>(comp);
    for (size_t k = 0; k < list.items.size(); ++k) {
      const Shape& in = *list.items[k];
      auto run = [&](const TopTools_IndexedMapOfShape& m, uint8_t kind, const TopTools_IndexedMapOfShape& om) {
        for (int i = 1; i <= m.Extent(); ++i) {
          SubHist h;
          h.operand = uint8_t(k);
          h.kind = kind;
          h.index = uint32_t(i - 1);
          h.deleted = false;
          h.lost = 0;
          h.self_modified = false;
          int j = om.FindIndex(m(i));
          h.present = j > 0 ? j - 1 : -1;
          h.kept = h.present;
          hist.push_back(std::move(h));
        }
      };
      run(in.faces, 0, out->faces);
      run(in.edges, 1, out->edges);
    }
    return out;
  });
}

BBox bbox(const Shape& s) {
  BBox r;
  Bnd_Box bb;
  BRepBndLib::AddOptimal(s.shape, bb, false, false);
  if (bb.IsVoid()) return r;
  double x0, y0, z0, x1, y1, z1;
  bb.Get(x0, y0, z0, x1, y1, z1);
  r.min = toV3(gp_XYZ(x0, y0, z0));
  r.max = toV3(gp_XYZ(x1, y1, z1));
  return r;
}

// ---------------------------------------------------------------------------
// queries

uint32_t face_count(const Shape& s) { return uint32_t(s.faces.Extent()); }
uint32_t edge_count(const Shape& s) { return uint32_t(s.edges.Extent()); }

namespace {
struct OrientedShapeHash {
  size_t operator()(const TopoDS_Shape& s) const {
    return std::hash<TopoDS_Shape>{}(s) * 4 + size_t(s.Orientation());
  }
};
struct OrientedShapeEq {
  bool operator()(const TopoDS_Shape& a, const TopoDS_Shape& b) const { return a.IsEqual(b); }
};
}  // namespace

struct FaceInfoCache::Impl {
  std::unordered_map<TopoDS_Shape, FaceInfo, OrientedShapeHash, OrientedShapeEq> map;
};
FaceInfoCache::FaceInfoCache() : impl(std::make_unique<Impl>()) {}
FaceInfoCache::~FaceInfoCache() = default;
std::unique_ptr<FaceInfoCache> new_face_info_cache() { return std::make_unique<FaceInfoCache>(); }

rust::Vec<FaceInfo> face_infos(const Shape& s, FaceInfoCache& cache) {
  auto& map = cache.impl->map;
  rust::Vec<FaceInfo> v;
  for (int i = 1; i <= s.faces.Extent(); ++i) {
    const TopoDS_Shape& f = s.faces(i);
    auto it = map.find(f);
    if (it == map.end()) it = map.emplace(f, face_info(TopoDS::Face(f))).first;
    v.push_back(it->second);
  }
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

void edge_polylines(const Shape& s, double lin_defl, double ang_defl, EdgePolylines& out) {
  guarded("edge_polylines", [&] {
    auto push = [&](const gp_Pnt& p) {
      out.points.push_back(p.X());
      out.points.push_back(p.Y());
      out.points.push_back(p.Z());
    };
    out.offsets.push_back(0);
    for (int i = 1; i <= s.edges.Extent(); ++i) {
      const TopoDS_Edge& e = TopoDS::Edge(s.edges(i));
      if (!BRep_Tool::Degenerated(e)) {
        BRepAdaptor_Curve c(e);
        if (c.GetType() == GeomAbs_Line) {
          push(c.Value(c.FirstParameter()));
          push(c.Value(c.LastParameter()));
        } else {
          // sequential sampling along the curve's parameter: deterministic
          GCPnts_TangentialDeflection d(c, ang_defl, lin_defl, 2);
          for (int k = 1; k <= d.NbPoints(); ++k) push(d.Value(k));
        }
      }
      out.offsets.push_back(uint32_t(out.points.size() / 3));
    }
    return 0;
  });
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

double surface_area(const Shape& s) {
  GProp_GProps props;
  BRepGProp::SurfaceProperties(s.shape, props);
  return props.Mass();
}

bool is_valid(const Shape& s) { return BRepCheck_Analyzer(s.shape).IsValid(); }

rust::Vec<double> face_distances(const Shape& s, rust::Slice<const uint32_t> faces, V3 p) {
  return guarded("face_distances", [&] {
    // exact shortest distance from a point to each face (picks, spec §8);
    // unlike tessellating, this leaves the faces' triangulation alone
    TopoDS_Vertex v = BRepBuilderAPI_MakeVertex(P(p)).Vertex();
    rust::Vec<double> out;
    for (uint32_t f : faces) {
      if (f >= uint32_t(s.faces.Extent())) throw std::runtime_error("face_distances: no such face");
      BRepExtrema_DistShapeShape d(v, s.faces(int(f) + 1));
      if (!d.IsDone() || d.NbSolution() == 0)
        throw std::runtime_error("face_distances: no distance found");
      out.push_back(d.Value());
    }
    return out;
  });
}

void tessellate(const Shape& s, double lin_defl, double ang_defl, bool keep, MeshOut& out) {
  guarded("tessellate", [&] {
    // NB: BRepMesh stores the triangulation on the (shared) TShape of each
    // face, i.e. it mutates faces that may also belong to earlier shapes.
    // Without `keep`, the shape is meshed from scratch and its
    // triangulations are removed again afterwards, so it stays exactly as
    // an op made it (shapes reused across evaluations, `MemoKernel`).
    struct Cleaner {
      const TopoDS_Shape& shape;
      bool on;
      ~Cleaner() {
        if (on) BRepTools::Clean(shape);
      }
    } cleaner{s.shape, !keep};
    if (!keep) BRepTools::Clean(s.shape);
    BRepMesh_IncrementalMesh mesh(s.shape, lin_defl, false, ang_defl, false);  // not parallel: deterministic output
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

// ---------------------------------------------------------------------------
// STEP export

// Writes every shape as one product (named `names[i]`) of an AP214 file in
// mm. The header carries fixed values instead of the time, user and OCCT
// version, so the same shapes always give the same bytes.
rust::Vec<uint8_t> write_step(const ShapeList& list, rust::Slice<const rust::String> names) {
  return guarded("step", [&] {
    if (list.items.empty()) fail("step: nothing to write");
    if (names.size() != list.items.size()) fail("step: one name per shape required");
    STEPControl_Writer w;
    {
      // no transfer statistics on stdout
      const Handle(Transfer_FinderProcess)& fp = w.WS()->TransferWriter()->FinderProcess();
      Handle(Message_Messenger) quiet = new Message_Messenger();
      quiet->ChangePrinters().Clear();
      fp->SetMessenger(quiet);
      fp->SetTraceLevel(0);
    }
    for (size_t i = 0; i < list.items.size(); ++i) {
      DESTEP_Parameters params;
      params.WriteUnit = UnitsMethods_LengthUnit_Millimeter;
      params.WriteProductName = TCollection_AsciiString(std::string(names[i]).c_str());
      if (w.Transfer(list.items[i]->shape, STEPControl_AsIs, params) != IFSelect_RetDone)
        fail("step: could not translate shape " + std::string(names[i]));
    }
    // OCCT appends a process-wide counter to product names ("plate 3"):
    // set them again, in transfer order.
    {
      Handle(StepData_StepModel) m = w.Model();
      size_t k = 0;
      for (int i = 1; i <= m->NbEntities(); ++i) {
        Handle(StepBasic_Product) p = Handle(StepBasic_Product)::DownCast(m->Value(i));
        if (p.IsNull() || k >= names.size()) continue;
        Handle(TCollection_HAsciiString) n = new TCollection_HAsciiString(std::string(names[k++]).c_str());
        p->SetId(n);
        p->SetName(n);
      }
    }
    APIHeaderSection_MakeHeader mh(w.Model());
    mh.SetName(new TCollection_HAsciiString("makeshift"));
    mh.SetTimeStamp(new TCollection_HAsciiString("1970-01-01T00:00:00"));
    mh.SetAuthorValue(1, new TCollection_HAsciiString(""));
    mh.SetOrganizationValue(1, new TCollection_HAsciiString(""));
    mh.SetPreprocessorVersion(new TCollection_HAsciiString("makeshift"));
    mh.SetOriginatingSystem(new TCollection_HAsciiString("makeshift"));
    mh.SetAuthorisation(new TCollection_HAsciiString(""));
    std::ostringstream os;
    if (w.WriteStream(os) != IFSelect_RetDone) fail("step: writing failed");
    const std::string s = os.str();
    rust::Vec<uint8_t> out;
    out.reserve(s.size());
    for (char c : s) out.push_back(uint8_t(c));
    return out;
  });
}

}  // namespace makeshift
