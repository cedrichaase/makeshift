// gap FILE [ROT_Y_DEG]: closest points between two solids, and their common volume when one is nudged along x and z
#include <STEPControl_Reader.hxx>
#include <TopExp_Explorer.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepBuilderAPI_MakeShape.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepGProp.hxx>
#include <GProp_GProps.hxx>
#include <cstdio>
#include <cstdlib>
#include <cmath>
int main(int c,char**v){STEPControl_Reader r;r.ReadFile(v[1]);r.TransferRoots();TopoDS_Shape s=r.OneShape();
 gp_Trsf t;t.SetRotation(gp_Ax1(gp_Pnt(0,0,0),gp_Dir(0,1,0)),(c>2?atof(v[2]):0)*M_PI/180);s=BRepBuilderAPI_Transform(s,t,true).Shape();
 TopExp_Explorer e(s,TopAbs_SOLID);TopoDS_Shape a=e.Current();e.Next();TopoDS_Shape b=e.Current();
 BRepExtrema_DistShapeShape d(a,b);d.Perform();for(int i=1;i<=d.NbSolution();i++){gp_Pnt p=d.PointOnShape1(i),q=d.PointOnShape2(i);printf("d=%.4f P1 %.3f %.3f %.3f P2 %.3f %.3f %.3f\n",d.Value(),p.X(),p.Y(),p.Z(),q.X(),q.Y(),q.Z());if(i>6)break;}
 // growth test: common volume of part1 with part2 translated by dx
 for(double dx: {0.04,0.1,0.5,1.0,-0.04,-0.1,-1.0}){gp_Trsf m;m.SetTranslation(gp_Vec(dx,0,0));TopoDS_Shape bb=BRepBuilderAPI_Transform(b,m,true).Shape();GProp_GProps p;BRepGProp::VolumeProperties(BRepAlgoAPI_Common(a,bb).Shape(),p);printf("dx %.2f overlap %.3f\n",dx,p.Mass());}
 for(double dz: {0.04,0.1,0.5,1.0,-0.04,-0.1,-1.0}){gp_Trsf m;m.SetTranslation(gp_Vec(0,0,dz));TopoDS_Shape bb=BRepBuilderAPI_Transform(b,m,true).Shape();GProp_GProps p;BRepGProp::VolumeProperties(BRepAlgoAPI_Common(a,bb).Shape(),p);printf("dz %.2f overlap %.3f\n",dz,p.Mass());}
}
