#!/usr/bin/env bash
# The AMDNR package: cyberpunkvrport\amdnr\ as it goes into the game's folder. No NVIDIA file and no model is in it.
#   package.sh <built amdnr_core.dll> <DLSSNR-AMD's unpacked Windows x86_64 release, the core's version> <new out dir>
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
core=${1:?core}; release=${2:?release}; out=${3:?out}
[[ ! -e "$out" ]] || { echo "$out exists already" >&2; exit 1; }
dst="$out/cyberpunkvrport/amdnr"
mkdir -p -- "$dst/dlssnr-amd" "$dst/model-tools"
cp -- "$core" "$dst/amdnr_core.dll"
cp -- "$here/dlssnr-amd.ini" "$here/make_model.bat" "$dst/"
# the networks the page offers: 310.9.16's, its faster version at its two levels, and 310.8.0's
for d in shaders aco CC_SMALL_FP8_OPTIMIZED CC_SMALL_FP8_OPTIMIZED-performance; do cp -r -- "$release/dlssnr-amd/$d" "$dst/dlssnr-amd/"; done
cp -- "$here/make_model.ps1" "$release/model-tools/dlssnr_extract_model.exe" "$release/CC_SMALL_FP8_OPTIMIZED/CC_SMALL_FP8_OPTIMIZED.delta" \
    "$release/CC_SMALL_FP8_OPTIMIZED/CC_SMALL_FP8_OPTIMIZED.bin.sha256" "$dst/model-tools/"
cp -- "$here/LICENSES.txt" "$dst/"
[[ -z "$(find "$out" -iname 'nvngx*' -o -name 'CC_*.bin')" ]] || { echo "an NVIDIA file or a model is in the package" >&2; exit 1; }
echo "$out: $(find "$out" -type f | wc -l) files, $(du -sm "$out" | cut -f1) MB"
