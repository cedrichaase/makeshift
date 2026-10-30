// bb FILE ROT_Y_DEG : exact-ish bbox (fine mesh + optimal), volume, area, face count after rotating about world Y
#include <STEPControl_Reader.hxx>
#include <TopExp_Explorer.hxx>
#include <TopExp.hxx>
#include <TopTools_IndexedMapOfShape.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepBndLib.hxx>
#include <Bnd_Box.hxx>
#include <BRepGProp.hxx>
#include <GProp_GProps.hxx>
#include <gp_Ax1.hxx>
#include <cstdio>
#include <cstdlib>
#include <cmath>
int main(int c,char**v){STEPControl_Reader r;if(r.ReadFile(v[1])!=IFSelect_RetDone)return 1;r.TransferRoots();TopoDS_Shape s=r.OneShape();
 double rot=atof(v[2]);gp_Trsf t;t.SetRotation(gp_Ax1(gp_Pnt(0,0,0),gp_Dir(0,1,0)),rot*M_PI/180);s=BRepBuilderAPI_Transform(s,t,true).Shape();
 BRepMesh_IncrementalMesh m(s,0.001,false,0.05);
 Bnd_Box b;BRepBndLib::AddOptimal(s,b,true,false);double a,cc,d,e,f,g;b.Get(a,cc,d,e,f,g);
 GProp_GProps vp,sp;BRepGProp::VolumeProperties(s,vp);BRepGProp::SurfaceProperties(s,sp);
 TopTools_IndexedMapOfShape F;TopExp::MapShapes(s,TopAbs_FACE,F);
 printf("rot %.3f: min %.3f %.3f %.3f max %.3f %.3f %.3f size %.3f %.3f %.3f vol %.3f area %.3f faces %d\n",rot,a,cc,d,e,f,g,e-a,f-cc,g-d,vp.Mass(),sp.Mass(),F.Extent());
}
