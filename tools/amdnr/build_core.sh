#!/usr/bin/env bash
# amdnr_core.dll, the AMD runtime of the port's neural render: DLSSNR-AMD's NGX core with its D3D12 passthrough, without
# its menu. Run with Git Bash (or Linux) on a checkout of DLSSNR-AMD with its pinned headers in place (its fetch_deps.sh:
# toolchain/Vulkan-Headers and artifacts/ref/DLSS5-Feeder are all this needs):
#
#   CXX=<x86_64-w64-mingw32-g++> build_core.sh <DLSSNR-AMD checkout> <out dir>
#
# core.patch is made against v0.1.1-alpha-hotfix (94190508).
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
src=$(cd -- "${1:?usage: build_core.sh <DLSSNR-AMD checkout> <out dir>}" && pwd)
mkdir -p -- "${2:?usage: build_core.sh <DLSSNR-AMD checkout> <out dir>}"
out=$(cd -- "$2" && pwd)
cxx=${CXX:-x86_64-w64-mingw32-g++}
cc=${CC:-${cxx%g++*}gcc}
python=${PYTHON:-python3}
minhook=artifacts/ref/DLSS5-Feeder/external/minhook

cd -- "$src"
git apply --reverse --check "$here/core.patch" 2>/dev/null || git apply "$here/core.patch"
"$python" windows/build/generate_device_chain.py toolchain/Vulkan-Headers "$out/nr_device_chain_sizes.hpp" > /dev/null
stamp="$(bash windows/build/version.sh)-cvr"
common=(-std=c++17 -O2 -DNDEBUG -DNR_BUILD_STAMP="\"$stamp\"" -DNR_INT4=1 -Itoolchain/Vulkan-Headers/include -Iwindows/src
        -Iwindows/src/core -Iwindows/src/pe -I"$minhook/include" -I"$out")
source windows/build/arch/rdna4.sh
source windows/build/parallel.sh

units=(core/nr_native_plan core/nr_renodx core/nr_frame_reuse core/nr_wilsjo2 pe/nr_pe_log pe/nr_pe_crash pe/nr_pe_interop
       pe/nr_vram_ledger pe/nr_pe_vkdevice pe/nr_pe_session pe/nr_pe_bridge pe/nr_pe_d3d12split pe/nr_pe_config
       pe/nr_dlssnr_model pe/nr_pe_renodx_route pe/nr_pe_control pe/nr_screenshot pe/nr_d3d12_direct_state
       pe/nr_d3d12_passthrough pe/nr_d3d12_passthrough_backend pe/nr_d3d12_passthrough_net pe/nr_renodx_d3d12
       pe/nr_frame_reuse_d3d12 pe/nr_ngx_core)
objs=("$out/nr_runtime.o" "$out/amdnr_start.o")
par "$cxx" "${common[@]}" "${NR_PRODUCT_DEFINES[@]}" -c windows/src/core/nr_runtime.cpp -o "$out/nr_runtime.o"
par "$cxx" "${common[@]}" -c "$here/amdnr_start.cpp" -o "$out/amdnr_start.o"
for u in "${units[@]}"; do
    par "$cxx" "${common[@]}" -c "windows/src/$u.cpp" -o "$out/${u##*/}.o"
    objs+=("$out/${u##*/}.o")
done
for u in hook buffer trampoline hde/hde64; do
    par "$cc" -O2 -I"$minhook/include" -I"$minhook/src" -c "$minhook/src/$u.c" -o "$out/mh_${u##*/}.o"
    objs+=("$out/mh_${u##*/}.o")
done
par_wait

ldflags=(-ld3d12 -ld3d11 -ldxgi -lole32 -lversion -static -static-libgcc -static-libstdc++)
# Vulkan is resolved at run time, never imported (windows/build/vulkan_lazy.sh)
NR_MINGW_CC="$cc" bash windows/build/vulkan_lazy.sh "$out" "$cxx" -shared "${objs[@]}" "${ldflags[@]}"
"$cxx" -shared -s -o "$out/amdnr_core.dll" "${objs[@]}" "$out/vulkan_lazy_s.o" "$out/vulkan_lazy_c.o" "${ldflags[@]}"
echo "built $out/amdnr_core.dll ($(stat -c %s "$out/amdnr_core.dll") bytes)"
