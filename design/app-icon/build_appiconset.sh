#!/bin/bash
# usage: build_set.sh master.png outdir
set -e; src=$1; out=$2/AppIcon.appiconset; mkdir -p "$out"
for s in 16 32 128 256 512; do
  convert "$src" -filter Lanczos -resize ${s}x${s} "$out/icon_${s}x${s}.png"
  convert "$src" -filter Lanczos -resize $((s*2))x$((s*2)) "$out/icon_${s}x${s}@2x.png"
done
python3 - "$out" <<'PY'
import json,sys
imgs=[]
for s in (16,32,128,256,512):
    for sc in (1,2):
        imgs.append({"filename":f"icon_{s}x{s}{'@2x' if sc==2 else ''}.png","idiom":"mac","scale":f"{sc}x","size":f"{s}x{s}"})
json.dump({"images":imgs,"info":{"author":"xcode","version":1}},open(sys.argv[1]+"/Contents.json","w"),indent=2)
PY
