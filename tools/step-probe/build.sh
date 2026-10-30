#!/bin/sh
# Build the probes against OCCT 7.9 (Linux: /usr by default; macOS: set
# OCCT_DIR=/opt/homebrew/opt/opencascade). Binaries go to bin/ (git-ignored).
set -e
cd "$(dirname "$0")"
OCCT=${OCCT_DIR:-/usr}
INC=$OCCT/include/opencascade
LIBS="-lTKernel -lTKMath -lTKG2d -lTKG3d -lTKGeomBase -lTKBRep -lTKGeomAlgo -lTKTopAlgo -lTKPrim -lTKBO -lTKBool -lTKMesh -lTKShHealing -lTKXSBase -lTKDESTEP -lTKDE"
mkdir -p bin
for t in faces bbox gap section; do
  ${CXX:-c++} -std=c++17 -O1 -I"$INC" "$t.cpp" -L"$OCCT/lib" $LIBS -o "bin/$t"
done
