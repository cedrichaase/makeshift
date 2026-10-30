#!/bin/sh
# Build the probes against the system OCCT (Linux: /usr; macOS: set OCCT_DIR).
set -e
cd "$(dirname "$0")"
OCCT=${OCCT_DIR:-/usr}
INC=$OCCT/include/opencascade
LIBS="-lTKernel -lTKMath -lTKG2d -lTKG3d -lTKGeomBase -lTKBRep -lTKGeomAlgo -lTKTopAlgo -lTKPrim -lTKBO -lTKBool -lTKMesh -lTKShHealing -lTKXSBase -lTKDESTEP -lTKDE"
mkdir -p bin
for t in faces faces_rot30 bbox gap section; do
  g++ -std=c++17 -O1 -I"$INC" "$t.cpp" -L"$OCCT/lib" $LIBS -o "bin/$t"
done
