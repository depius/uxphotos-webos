"""Regression checks for pre-main ARM loader failures."""
import struct
import unittest

from legacy_elf import Elf


def arm_executable(gap=0, kind=2, flags=1, relocation=21, extra=()):
    data = bytearray(0x1400)
    segments = [
        (1, 0, 0x10000, 0x10000, 0x600, 0x600, 5, 4096),
        (1, 0x1000, 0x11000, 0x11000, 0x400, 0x400, 6, 4096),
        (3, 0x190, 0x10190, 0x10190, 19, 19, 4, 1),
        (2, 0x1040, 0x11040, 0x11040, 0x80, 0x80, 6, 4),
        (0x6474e552, 0x1000, 0x11000, 0x11000, 0x300, 0x300, 4, 1),
        (7, 0x1000, 0x11000, 0x11000, 8, 16, 4, 8),
    ]
    data[:7] = b"\x7fELF\x01\x01\x01"
    struct.pack_into("<HHIIIIIHHHHHH", data, 16, kind, 40, 1, 0x10200, 52, 0,
                     0x05000200, 52, 32, len(segments), 0, 0, 0)
    for i, segment in enumerate(segments):
        struct.pack_into("<8I", data, 52 + i * 32, *segment)
    data[0x190:0x1a3] = b"/lib/ld-linux.so.3\0"
    tags = [(4, 0x10500), (0x6ffffef5, 0x10520), (30, 8), (0x6ffffffb, flags),
            (17, 0x10300), (18, 8), (19, 8), (20, 17), (23, 0x10308 + gap), (2, 8),
            *extra, (0, 0)]
    for i, tag in enumerate(tags):
        struct.pack_into("<II", data, 0x1040 + i * 8, *tag)
    struct.pack_into("<II", data, 0x300, 0x11010, 0x100 | relocation)
    struct.pack_into("<II", data, 0x308 + gap, 0x11014, 0x100 | 22)
    return bytes(data)


class StartupCompatibilityTests(unittest.TestCase):
    def test_adjacent_arm_rel_and_plt_pass(self):
        self.assertIn("1 REL and 1 PLT", Elf(arm_executable()).enforce("exec"))

    def test_gapped_tables_fail_even_for_nonpie(self):
        with self.assertRaisesRegex(ValueError, "requires adjacent"):
            Elf(arm_executable(gap=16)).enforce("exec")

    def test_gapped_tables_also_fail_when_the_prog_is_pie(self):
        with self.assertRaisesRegex(ValueError, "requires adjacent"):
            Elf(arm_executable(gap=16, kind=3, flags=0x08000001)).enforce("pie-probe")

    def test_pie_flag_policy_matches_role(self):
        pie = Elf(arm_executable(kind=3, flags=0x08000001))
        self.assertIn("pie-probe", pie.enforce("pie-probe"))
        with self.assertRaisesRegex(ValueError, "ET_EXEC"):
            pie.enforce("exec")

    def test_rejects_relr_and_arm_irelative(self):
        with self.assertRaisesRegex(ValueError, "DT_RELR"):
            Elf(arm_executable(extra=((36, 0x10500),))).enforce("exec")
        with self.assertRaisesRegex(ValueError, "relocation type 160"):
            Elf(arm_executable(relocation=160)).enforce("exec")

    def test_rejects_bad_relcount(self):
        with self.assertRaisesRegex(ValueError, "DT_RELCOUNT"):
            Elf(arm_executable(extra=((0x6ffffffa, 1),))).enforce("exec")

    def test_static_policy_rejects_an_interpreter(self):
        with self.assertRaisesRegex(ValueError, "preloads"):
            Elf(arm_executable()).enforce("static")


if __name__ == "__main__":
    unittest.main()
