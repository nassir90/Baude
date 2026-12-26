#!/bin/sh
# The C compiler for the Linux apps (BLOOD_CC): clang, told where wgpu-native is (tools/linux_wgpu.sh .toolchain/wgpu).
# -U__ELF__: Blood lets no package from outside have inline assembly, and its own `ui` names its libraries by some, all that reads __ELF__ there.
# Without it that's left out, and desktop/package.blood names them.
W=${WGPU_DIR:-$(cd "$(dirname "$0")/.." && pwd -P)/.toolchain/wgpu}
I=/usr/include
exec clang -DUI_LINUX_HAS_WGPU=1 -Wno-unused-command-line-argument -U__ELF__ -I"$W/include" -idirafter $I/dbus-1.0 -idirafter $I/freetype2 -idirafter $I/harfbuzz -L"$W/lib" "$@"
