"""Structural release gate for the 32-bit ARM glibc 2.19 loader."""
from dataclasses import dataclass
import struct

PT_LOAD, PT_DYNAMIC, PT_INTERP, PT_TLS, PT_GNU_RELRO = 1, 2, 3, 7, 0x6474E552
DT_NULL, DT_PLTRELSZ, DT_HASH, DT_REL, DT_RELSZ, DT_RELENT = 0, 2, 4, 17, 18, 19
DT_PLTREL, DT_JMPREL, DT_FLAGS, DT_FLAGS_1, DT_RELCOUNT = 20, 23, 30, 0x6FFFFFFB, 0x6FFFFFFA
DT_GNU_HASH = 0x6FFFFEF5
ARM_RELATIVE = 23
ARM_JUMP_SLOT = 22
# Formats and dynamic features outside the selected firmware contract.
FORBIDDEN = {
    7: "DT_RELA", 8: "DT_RELASZ", 9: "DT_RELAENT",
    15: "DT_RPATH", 22: "DT_TEXTREL", 29: "DT_RUNPATH",
    35: "DT_RELRSZ", 36: "DT_RELR", 37: "DT_RELRENT",
    0x6000000f: "DT_ANDROID_REL", 0x60000010: "DT_ANDROID_RELSZ",
    0x60000011: "DT_ANDROID_RELA", 0x60000012: "DT_ANDROID_RELASZ",
    0x6fffe000: "DT_ANDROID_RELR", 0x6fffe001: "DT_ANDROID_RELRSZ",
    0x6fffe003: "DT_ANDROID_RELRENT",
}
ARM_DYN = {2, 17, 18, 19, 20, 21, ARM_RELATIVE}


def require(condition, message):
    if not condition:
        raise ValueError(message)


@dataclass(frozen=True)
class Segment:
    kind: int
    offset: int
    address: int
    physical: int
    file_size: int
    memory_size: int
    flags: int
    alignment: int

    def holds(self, address, size, file_backed=False):
        length = self.file_size if file_backed else self.memory_size
        return self.address <= address and address + size <= self.address + length


class Elf:
    def __init__(self, data):
        require(len(data) >= 52 and data[:7] == b"\x7fELF\x01\x01\x01",
                "Expected little-endian ELF32")
        self.data = data
        self.kind, machine, version, self.entry, phoff, _, self.flags, ehsize, size, count = (
            struct.unpack_from("<HHIIIIIHHH", data, 16))
        require(machine == 40 and version == 1 and self.flags & 0xff000600 == 0x05000200,
                "Expected ARM EABI5 soft float")
        require(ehsize == 52 and size == 32 and 0 < count <= 64 and 52 <= phoff <= len(data) - size * count,
                "Invalid program header table")
        self.segments = [Segment(*values) for values in
                         struct.iter_unpack("<8I", data[phoff:phoff + size * count])]
        self.loads = sorted(self.of_type(PT_LOAD), key=lambda p: p.address)
        require(self.loads, "Missing load segments")
        for segment in self.segments:
            require(segment.offset + segment.file_size <= len(data), "Segment extends outside ELF file")
        for load in self.loads:
            require(load.file_size <= load.memory_size, "Invalid load extent")
            require(load.alignment in (4096, 65536) and
                    (load.address - load.offset) % load.alignment == 0,
                    "Unexpected PT_LOAD alignment or congruence")
            require(load.flags & 3 != 3, "Writable executable load")
        require(all(a.address + a.memory_size <= b.address for a, b in zip(self.loads, self.loads[1:])),
                "Overlapping PT_LOAD segments")
        require(any(p.flags & 1 and p.holds(self.entry & ~1, 2, True) for p in self.loads),
                "Entry point outside executable file-backed load")
        self.tags = {}
        dynamic = self.of_type(PT_DYNAMIC)
        require(len(dynamic) <= 1, "Duplicate PT_DYNAMIC headers")
        if dynamic:
            segment = dynamic[0]
            require(segment.file_size and segment.file_size % 8 == 0, "Invalid PT_DYNAMIC extent")
            raw = self.virtual(segment.address, segment.file_size)
            for tag, value in struct.iter_unpack("<II", raw):
                if tag == DT_NULL:
                    break
                # DT_NEEDED may be repeated. The release script validates names separately.
                require(tag == 1 or tag not in self.tags, f"Duplicate dynamic tag {tag:#x}")
                self.tags[tag] = value
            else:
                raise ValueError("Missing DT_NULL")

    def of_type(self, kind):
        return [p for p in self.segments if p.kind == kind]

    def virtual(self, address, size):
        for p in self.loads:
            if p.holds(address, size, True):
                offset = p.offset + address - p.address
                return self.data[offset:offset + size]
        raise ValueError(f"Unmapped ELF range at {address:#x} ({size} bytes)")

    def relocations(self, address, size):
        require(address > 0 and address % 4 == 0 and size > 0 and size % 8 == 0,
                "Invalid Elf32_Rel range")
        return list(struct.iter_unpack("<II", self.virtual(address, size)))

    def enforce(self, mode):
        require(mode in {"exec", "static", "pie-probe"}, "Unknown ELF policy")
        require(self.kind == (3 if mode == "pie-probe" else 2),
                "Expected a linked ET_EXEC or an explicitly selected PIE comparison")
        for tls in self.of_type(PT_TLS):
            require(tls.file_size <= tls.memory_size and
                    tls.alignment in (1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096) and
                    (tls.address - tls.offset) % tls.alignment == 0,
                    "Invalid static TLS template")
            self.virtual(tls.address, tls.file_size)
        if mode == "static":
            require(not self.of_type(PT_DYNAMIC) and not self.of_type(PT_INTERP),
                    "Static launcher may not use the dynamic loader or preloads")
            return "Static ARM ET_EXEC; no PT_INTERP, dynamic tags or dynamic relocations."

        interps = self.of_type(PT_INTERP)
        require(len(interps) == 1, "Expected exactly one ELF interpreter")
        interp = interps[0]
        require(self.data[interp.offset:interp.offset + interp.file_size] == b"/lib/ld-linux.so.3\0",
                "Wrong firmware interpreter")
        tags = self.tags
        require(tags, "Dynamic app has no dynamic table")
        for key, name in FORBIDDEN.items():
            require(key not in tags, f"Unsupported dynamic tag {name}")
        require(not tags.get(DT_FLAGS, 0) & ~8, "Unexpected DT_FLAGS")
        expected_flags = 1 | (0x08000000 if mode == "pie-probe" else 0)
        require(tags.get(DT_FLAGS_1, 0) == expected_flags, "Unexpected DT_FLAGS_1 for eager binding")
        require(DT_HASH in tags and DT_GNU_HASH in tags, "Expected SysV and GNU hashes")
        require(len(self.of_type(PT_GNU_RELRO)) == 1, "Expected PT_GNU_RELRO")
        relro = self.of_type(PT_GNU_RELRO)[0]
        require(relro.memory_size > 0 and any(p.flags & 2 and p.holds(relro.address, relro.memory_size) for p in self.loads),
                "RELRO outside writable load")

        rel, size = tags.get(DT_REL, 0), tags.get(DT_RELSZ, 0)
        jmprel, plt_size = tags.get(DT_JMPREL, 0), tags.get(DT_PLTRELSZ, 0)
        require(bool(rel) == bool(size) and bool(jmprel) == bool(plt_size),
                "Incomplete relocation table")
        if size:
            require(tags.get(DT_RELENT) == 8, "Unexpected DT_RELENT")
        if plt_size:
            require(tags.get(DT_PLTREL) == DT_REL, "Unexpected PLT relocation format")
        if size and plt_size:
            require(rel + size == jmprel,
                    f"glibc 2.19 eager binding requires adjacent REL and JMPREL (REL ends {rel + size:#x}, JMPREL begins {jmprel:#x})")
        dynamic = self.relocations(rel, size) if size else []
        plt = self.relocations(jmprel, plt_size) if plt_size else []
        count = tags.get(DT_RELCOUNT, 0)
        require(count <= len(dynamic) and all(info == ARM_RELATIVE for _, info in dynamic[:count]),
                "DT_RELCOUNT must describe a prefix of symbol-less R_ARM_RELATIVE entries")
        for table, accepted in ((dynamic, ARM_DYN), (plt, {ARM_JUMP_SLOT})):
            for address, info in table:
                require(info & 0xff in accepted, f"Unsupported ARM relocation type {info & 0xff}")
                require(address % 4 == 0 and any(p.flags & 2 and p.holds(address, 4) for p in self.loads),
                        f"Relocation target {address:#x} is outside a writable load")
        return (f"{mode}: eager binding, TLS/RELRO validated, both hashes, "
                f"{len(dynamic)} REL and {len(plt)} PLT entries. "
                f"REL end {rel + size:#x}, JMPREL start {jmprel:#x}.")
