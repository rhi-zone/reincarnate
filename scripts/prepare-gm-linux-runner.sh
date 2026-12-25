#!/usr/bin/env bash
# Make a directory the 32-bit GameMaker Linux runner can run from on NixOS, for
# `crates/formats/datawin/tests/gm_runner_probes.rs` (GM_PROBE_LINUX_RUNNER_DIR).
#
# usage: prepare-gm-linux-runner.sh <game directory holding `runner` and `lib/`> <output directory> [vidmode-stub]
#
# The runner is a 32-bit ELF with interpreter /lib/ld-linux.so.2 and needs libraries a NixOS host
# does not have at the usual paths. This copies `runner` and `lib/` (the game directory is only
# read), points the copy's interpreter and RPATH at the 32-bit libraries of steam-run's FHS
# root, and copies the libraries steam-run lacks (OpenAL, OpenSSL 1.0.0, GLU, Xrandr, Xrender)
# from the Steam runtime under ~/.local/share/Steam/ubuntu12_32/steam-runtime. Needs
# `patchelf` and `steam-run` on PATH.
#
# The directory Steam unpacks may lack libcrypto and libssl 1.0.0 (observed 2026-12-25) while
# `steam-runtime.tar.xz` beside it has them: extract the archive elsewhere and set
# STEAM_RUNTIME_DIR to the `steam-runtime` directory in it.
#
# With the third argument `vidmode-stub`, a stand-in for libXxf86vm (`gm-vidmode-stub.c`, built
# with `gcc -m32`) is searched first. The 1.0.0.1757 and 1.0.0.1763 runners (VA-11 Hall-A, 12 is
# Better Than 6) take a null pointer fault when the X server (Xvfb) has no
# XFree86-VidModeExtension; the Undertale runner (1.0.0.1539) does not.
set -euo pipefail

game=${1:?game directory}
out=${2:?output directory}

steam_run_root=$(sed -n 's#.*\(/nix/store/[a-z0-9]*-steam-run-[^ ]*-fhsenv-rootfs\)/\*.*#\1#p' "$(command -v steam-run)" | head -n1)
lib32=$steam_run_root/usr/lib32
[ -e "$lib32/ld-linux.so.2" ] || { echo "no 32-bit libraries under $steam_run_root" >&2; exit 1; }
rt=${STEAM_RUNTIME_DIR:-$HOME/.local/share/Steam/ubuntu12_32/steam-runtime}

mkdir -p "$out/rt"
cp "$game/runner" "$out/runner"
cp -r "$game/lib" "$out/"
chmod u+w "$out/runner"
cp -L "$rt/lib/i386-linux-gnu/libcrypto.so.1.0.0" "$rt/lib/i386-linux-gnu/libssl.so.1.0.0" "$out/rt/"
for l in libGLU.so.1 libopenal.so.1 libXrandr.so.2 libXrender.so.1; do
    cp -L "$rt/usr/lib/i386-linux-gnu/$l" "$out/rt/"
done
rpath="$lib32:\$ORIGIN/lib:\$ORIGIN/rt"
if [ "${3:-}" = vidmode-stub ]; then
    mkdir -p "$out/stub"
    gcc -m32 -nostdlib -shared -fno-stack-protector -Wl,-soname,libXxf86vm.so.1 \
        -o "$out/stub/libXxf86vm.so.1" "$(dirname "$0")/gm-vidmode-stub.c"
    rpath="\$ORIGIN/stub:$rpath"
fi
patchelf --set-interpreter "$lib32/ld-linux.so.2" --force-rpath --set-rpath "$rpath" "$out/runner"
echo "prepared $out"
