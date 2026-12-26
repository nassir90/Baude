"""Flag oversized static arm64 stack allocations, including LLVM's page probe loops.

python3 -I test/android_stack.py [libapp.so or APK]
"""
import pathlib
import struct
import sys
import zipfile


def frames(elf):
    if elf[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<H", elf, 18)[0] != 183:
        raise ValueError("expected an arm64 ELF")
    start, = struct.unpack_from("<Q", elf, 40)
    size, count = struct.unpack_from("<HH", elf, 58)
    if not start or not count:
        raise ValueError("missing ELF section headers")
    for section in range(count):
        flags, addr, off, length = struct.unpack_from("<QQQQ", elf, start + size * section + 8)
        if not flags & 4:
            continue
        code = memoryview(elf)[off:off+length].cast("I")
        for i, op in enumerate(code):
            # sub sp,sp,#pages,lsl #12 or sub xN,sp,#pages,lsl #12
            if op & 0xffc003e0 != 0xd14003e0:
                continue
            reg = op & 31
            n = ((op >> 10) & 4095) * 4096
            if reg != 31:
                # The probe writes every page down to the computed address.
                until = min(i + 24, len(code))
                j = next((k for k in range(i+1, until) if code[k] == 0xd14007ff), None)
                if j is None or (0xeb2063ff | reg << 16) not in code[j:until]:
                    continue
            else:
                j = i
            for op2 in code[j+1:j+9]:
                if op2 & 0xffc003ff == 0xd10003ff:
                    n += (op2 >> 10) & 4095
                    break
            yield n, addr + 4*i


def main():
    path = pathlib.Path(sys.argv[1]) if len(sys.argv)>1 else pathlib.Path(__file__).resolve().parents[1]/"android/out/apk/lib/arm64-v8a/libapp.so"
    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as apk:
            elf = apk.read("lib/arm64-v8a/libapp.so")
    else:
        elf = path.read_bytes()
    big = sorted(frames(elf), reverse=True)
    for n, pc in big:
        if n <= 256 * 1024:
            break
        print(f"0x{pc:x}: {n} bytes exceeds 256 KiB")
    print("Largest static page allocation", big[0][0] if big else 0)
    return int(bool(big and big[0][0] > 256 * 1024))


if __name__ == "__main__":
    sys.exit(main())
