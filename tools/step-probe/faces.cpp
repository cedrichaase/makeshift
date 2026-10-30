// faces FILE [ROT_Y_DEG [x]]: per-solid summary and one line per face, after rotating about world Y
#include <STEPControl_Reader.hxx>
#include <TopExp_Explorer.hxx>
#include <TopExp.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Face.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepGProp.hxx>
#include <GProp_GProps.hxx>
#include <Bnd_Box.hxx>
#include <BRepBndLib.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <TopTools_IndexedMapOfShape.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepTools.hxx>
#include <gp_Cylinder.hxx>
#include <gp_Cone.hxx>
#include <gp_Torus.hxx>
#include <cstdio>
#include <BRepBuilderAPI_Transform.hxx>
#include <gp_Trsf.hxx>
const char* tn[]={"Plane","Cyl","Cone","Sphere","Torus","Bezier","BSpline","Rev","Extr","Offset","Other"};
void rep(const char*n,const TopoDS_Shape&s){
 Bnd_Box b;BRepBndLib::AddOptimal(s,b,false,false);double a,c,d,e,f,g;b.Get(a,c,d,e,f,g);
 GProp_GProps v,sf;BRepGProp::VolumeProperties(s,v);BRepGProp::SurfaceProperties(s,sf);
 TopTools_IndexedMapOfShape F,E,S,So;TopExp::MapShapes(s,TopAbs_FACE,F);TopExp::MapShapes(s,TopAbs_EDGE,E);TopExp::MapShapes(s,TopAbs_SHELL,S);TopExp::MapShapes(s,TopAbs_SOLID,So);
 gp_Pnt cm=v.CentreOfMass();
 printf("## %s bbox [%.3f %.3f %.3f]-[%.3f %.3f %.3f] vol %.3f area %.3f solids %d shells %d faces %d edges %d valid %d COM %.3f %.3f %.3f\n",n,a,c,d,e,f,g,v.Mass(),sf.Mass(),So.Extent(),S.Extent(),F.Extent(),E.Extent(),(int)BRepCheck_Analyzer(s).IsValid(),cm.X(),cm.Y(),cm.Z());
 for(int i=1;i<=F.Extent();i++){TopoDS_Face fc=TopoDS::Face(F(i));BRepAdaptor_Surface sa(fc);GProp_GProps p;BRepGProp::SurfaceProperties(fc,p);
  Bnd_Box fb;BRepBndLib::AddOptimal(fc,fb,false,false);double x0,y0,z0,x1,y1,z1;fb.Get(x0,y0,z0,x1,y1,z1);
  int t=(int)sa.GetType();bool rev=fc.Orientation()==TopAbs_REVERSED;
  printf("F%d %s A=%.2f ",i,tn[t],p.Mass());
  if(t==0){gp_Pln pl=sa.Plane();gp_Dir nd=pl.Axis().Direction();if(rev)nd.Reverse();gp_Pnt o=pl.Location();printf("n=(%.3f %.3f %.3f) d=%.3f ",nd.X(),nd.Y(),nd.Z(),nd.X()*o.X()+nd.Y()*o.Y()+nd.Z()*o.Z());}
  else if(t==1){gp_Cylinder cy=sa.Cylinder();gp_Pnt o=cy.Location();gp_Dir ax=cy.Axis().Direction();
   // concave test: normal at mid uv vs radial
   double u=(sa.FirstUParameter()+sa.LastUParameter())/2,vv=(sa.FirstVParameter()+sa.LastVParameter())/2;gp_Pnt P;gp_Vec du,dv;sa.D1(u,vv,P,du,dv);gp_Vec nn=du.Crossed(dv);if(rev)nn.Reverse();
   gp_Vec rad(gp_Pnt(o.X()+ax.X()*((P.X()-o.X())*ax.X()+(P.Y()-o.Y())*ax.Y()+(P.Z()-o.Z())*ax.Z()),o.Y()+ax.Y()*((P.X()-o.X())*ax.X()+(P.Y()-o.Y())*ax.Y()+(P.Z()-o.Z())*ax.Z()),o.Z()+ax.Z()*((P.X()-o.X())*ax.X()+(P.Y()-o.Y())*ax.Y()+(P.Z()-o.Z())*ax.Z())),P);
   printf("R=%.3f axis=(%.3f %.3f %.3f) loc=(%.3f %.3f %.3f) %s u=%.0f..%.0fdeg ",cy.Radius(),ax.X(),ax.Y(),ax.Z(),o.X(),o.Y(),o.Z(),nn.Dot(rad)>0?"CONVEX":"CONCAVE",(sa.LastUParameter()-sa.FirstUParameter())*57.2958,0.0);}
  else if(t==2){gp_Cone c=sa.Cone();gp_Pnt o=c.Location();gp_Dir ax=c.Axis().Direction();printf("semi=%.2fdeg R0=%.3f axis=(%.3f %.3f %.3f) loc=(%.3f %.3f %.3f) ",c.SemiAngle()*57.2958,c.RefRadius(),ax.X(),ax.Y(),ax.Z(),o.X(),o.Y(),o.Z());}
  else if(t==4){gp_Torus c=sa.Torus();gp_Pnt o=c.Location();gp_Dir ax=c.Axis().Direction();printf("R=%.3f r=%.3f axis=(%.3f %.3f %.3f) loc=(%.3f %.3f %.3f) ",c.MajorRadius(),c.MinorRadius(),ax.X(),ax.Y(),ax.Z(),o.X(),o.Y(),o.Z());}
  printf("bb=[%.2f %.2f %.2f]-[%.2f %.2f %.2f]\n",x0,y0,z0,x1,y1,z1);}
}
int main(int c,char**v){STEPControl_Reader r;if(r.ReadFile(v[1])!=IFSelect_RetDone)return 1;r.TransferRoots();TopoDS_Shape s=r.OneShape();
 double rot=c>2?atof(v[2]):0;if(rot!=0){gp_Trsf t;t.SetRotation(gp_Ax1(gp_Pnt(0,0,0),gp_Dir(0,1,0)),rot*M_PI/180);s=BRepBuilderAPI_Transform(s,t,true).Shape();}
 rep("whole",s);int k=0;for(TopExp_Explorer ex(s,TopAbs_SOLID);ex.More();ex.Next()){char n[20];sprintf(n,"solid%d",++k);if(c<4)rep(n,ex.Current());}
 if(k==2){TopExp_Explorer e1(s,TopAbs_SOLID);TopoDS_Shape a=e1.Current();e1.Next();TopoDS_Shape b=e1.Current();
  BRepExtrema_DistShapeShape d(a,b);d.Perform();printf("## min dist between solids %.5f\n",d.Value());
  BRepAlgoAPI_Common cm(a,b);GProp_GProps p;BRepGProp::VolumeProperties(cm.Shape(),p);printf("## common volume %.5f\n",p.Mass());}
}
