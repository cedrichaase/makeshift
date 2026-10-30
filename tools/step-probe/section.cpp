// sec FILE ROT_Y_DEG AXIS OFFSET [SOLIDIDX]: planar section, edges in 2D (other two axes)
#include <STEPControl_Reader.hxx>
#include <TopExp_Explorer.hxx>
#include <TopoDS.hxx>
#include <BRepAlgoAPI_Section.hxx>
#include <BRepAdaptor_Curve.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <gp_Pln.hxx>
#include <gp_Circ.hxx>
#include <BRep_Tool.hxx>
#include <cstdio>
#include <cstdlib>
#include <cmath>
int main(int c,char**v){STEPControl_Reader r;if(r.ReadFile(v[1])!=IFSelect_RetDone)return 1;r.TransferRoots();TopoDS_Shape s=r.OneShape();
 double rot=atof(v[2]);if(rot!=0){gp_Trsf t;t.SetRotation(gp_Ax1(gp_Pnt(0,0,0),gp_Dir(0,1,0)),rot*M_PI/180);s=BRepBuilderAPI_Transform(s,t,true).Shape();}
 char ax=v[3][0];double off=atof(v[4]);
 gp_Dir n= ax=='x'?gp_Dir(1,0,0):ax=='y'?gp_Dir(0,1,0):gp_Dir(0,0,1);
 gp_Pnt o(ax=='x'?off:0,ax=='y'?off:0,ax=='z'?off:0);
 BRepAlgoAPI_Section sec(s,gp_Pln(o,n));sec.Build();
 int i0= ax=='x'?1:0, i1= ax=='z'?1:2;
 auto P=[&](gp_Pnt p,int i){return i==0?p.X():i==1?p.Y():p.Z();};
 const char*nm="xyz";
 printf("# section %c=%.5f, 2D coords (%c,%c)\n",ax,off,nm[i0],nm[i1]);
 for(TopExp_Explorer e(sec.Shape(),TopAbs_EDGE);e.More();e.Next()){BRepAdaptor_Curve cv(TopoDS::Edge(e.Current()));
  gp_Pnt a=cv.Value(cv.FirstParameter()),b=cv.Value(cv.LastParameter());
  int t=cv.GetType();
  if(t==GeomAbs_Line)printf("L (%.5f,%.5f)-(%.5f,%.5f) len %.5f\n",P(a,i0),P(a,i1),P(b,i0),P(b,i1),a.Distance(b));
  else if(t==GeomAbs_Circle){gp_Circ ci=cv.Circle();gp_Pnt m=cv.Value((cv.FirstParameter()+cv.LastParameter())/2);printf("C (%.5f,%.5f)-(%.5f,%.5f) ctr (%.5f,%.5f) R %.5f mid (%.5f,%.5f)\n",P(a,i0),P(a,i1),P(b,i0),P(b,i1),P(ci.Location(),i0),P(ci.Location(),i1),ci.Radius(),P(m,i0),P(m,i1));}
  else {gp_Pnt m=cv.Value((cv.FirstParameter()+cv.LastParameter())/2);printf("T%d (%.5f,%.5f)-(%.5f,%.5f) mid (%.5f,%.5f)\n",t,P(a,i0),P(a,i1),P(b,i0),P(b,i1),P(m,i0),P(m,i1));}
 }}
