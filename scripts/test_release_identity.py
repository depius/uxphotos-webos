"""Reject stale revisions and engineering binaries even when they share a version."""
import hashlib
import unittest

from package import build_record, reject_private_build_paths


class ReleaseIdentity(unittest.TestCase):
    def setUp(self):
        self.commit = "b" * 40
        self.body = ("ELF UxPhotos 1.0.25 build=production:" + self.commit).encode()

    def test_exact_build_and_hash(self):
        record = build_record(self.body, "1.0.25", self.commit, "production").decode()
        self.assertIn("elf-sha256=" + hashlib.sha256(self.body).hexdigest() + "\n", record)

    def test_rejects_wrong_inputs_instead_of_matching_a_loose_sha(self):
        for version, commit, variant in [("1.0.24", self.commit, "production"),
                                         ("1.0.25", "c" * 40, "production"),
                                         ("1.0.25", self.commit, "media-test"),
                                         ("1.0.25", self.commit[:12], "production")]:
            with self.subTest(variant=variant, version=version, commit=commit):
                with self.assertRaises(ValueError):
                    build_record(self.body, version, commit, variant)

    def test_private_build_paths_are_rejected_without_printing_the_path(self):
        for path in (rb"C:\Users\fixture\project\src\app.rs",
                     b"d:/USERS/fixture/registry/src/lib.rs",
                     b"/home/fixture/.cargo/registry/src/lib.rs"):
            with self.subTest(path=path):
                with self.assertRaisesRegex(ValueError, "^Production executable contains an absolute user-home path$"):
                    reject_private_build_paths(b"\x00" + path + b"\x00")
        reject_private_build_paths(b"\x00/uxphotos/src/app.rs\x00/cargo/registry/src/lib.rs\x00")

    def test_no_fixture_in_production(self):
        for variant in ("engineering", "media-test"):
            body = self.body.replace(b"production", variant.encode())
            with self.assertRaises(ValueError):
                build_record(body, "1.0.25", self.commit, "production")


if __name__ == "__main__":
    unittest.main()
