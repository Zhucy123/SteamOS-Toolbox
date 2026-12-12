"""Exercise evidence and atomic publication without a release archive or test keys."""
import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest


spec = importlib.util.spec_from_file_location("publish_handoff", Path(__file__).with_name("publish-handoff.py"))
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)


class EvidenceTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.work = self.root / "input"
        self.work.mkdir()
        self.dest = self.root / "candidate"
        self.archive = "steamos-toolbox-0.2.0-beta.103-linux-x86_64.tar.gz"
        self.tree = "a" * 40
        (self.work / self.archive).write_bytes(b"test fixture, not a release package")
        (self.work / "release.manifest").write_text("test format\n", encoding="ascii")
        (self.work / "build-info.txt").write_text(f"git_tree={self.tree}\n", encoding="ascii")
        self.rows = {
            **dict.fromkeys(publisher.REQUIRED, "PASS"),
            **dict.fromkeys(publisher.OPTIONAL, "SKIPPED"),
            **dict.fromkeys(publisher.OUT_OF_SCOPE, "NOT_TESTED"),
        }
        self.write_matrix()

    def write_matrix(self, override_tree=None, override_digest=None):
        digest = override_digest or publisher.sha256(self.work / self.archive)
        tree = override_tree or self.tree
        matrix = f"git_tree\t{tree}\narchive\t{self.archive}\narchive_sha256\t{digest}\ncheck\tresult\tdetail\n"
        matrix += "".join(f"{name}\t{status}\tfixture\n" for name, status in sorted(self.rows.items()))
        (self.work / "verification.tsv").write_text(matrix, encoding="ascii")
        self.write_checksums()

    def write_checksums(self):
        files = sorted(p for p in self.work.iterdir() if p.name != "SHA256SUMS")
        manifest = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in files)
        (self.work / "SHA256SUMS").write_text(manifest, encoding="ascii")

    def publish(self):
        publisher.publish(self.work, self.archive, self.dest)

    def test_preserves_exact_coverage_and_refuses_existing_destination(self):
        self.publish()
        self.assertEqual((self.work / "verification.tsv").read_bytes(),
                         (self.dest / "verification.tsv").read_bytes())
        self.assertEqual(0o600, (self.dest / "verification.tsv").stat().st_mode & 0o777)
        with self.assertRaises(FileExistsError):
            self.publish()
        self.assertEqual((self.work / self.archive).read_bytes(), (self.dest / self.archive).read_bytes())

    def test_refuses_changed_archive_before_publishing(self):
        (self.work / self.archive).write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            self.publish()
        self.assertFalse(self.dest.exists())

    def test_refuses_wrong_tree_or_archive_even_with_fresh_checksums(self):
        for fields in ({"override_tree": "b" * 40}, {"override_digest": "1" * 64}):
            with self.subTest(fields=fields):
                self.write_matrix(**fields)
                with self.assertRaisesRegex(ValueError, "identify this archive and Git tree"):
                    self.publish()
                self.assertFalse(self.dest.exists())

    def test_refuses_missing_row_and_false_success(self):
        del self.rows["x11-windows"]
        self.write_matrix()
        with self.assertRaisesRegex(ValueError, "missing or unknown"):
            self.publish()
        self.rows["x11-windows"] = "SKIPPED"
        for altered in ({"arm64-native": "PASS"}, {"jammy-gui-libs": "PASS"}, {"signed-offline": "SKIPPED"}):
            with self.subTest(altered=altered):
                original = self.rows.copy()
                self.rows.update(altered)
                self.write_matrix()
                with self.assertRaisesRegex(ValueError, "impossible or incomplete"):
                    self.publish()
                self.rows = original
        self.assertFalse(self.dest.exists())

    def test_refuses_symlink_input(self):
        payload = self.work / self.archive
        outside = self.root / "not-an-input"
        payload.rename(outside)
        payload.symlink_to(outside)
        with self.assertRaises(OSError):
            self.publish()
        self.assertFalse(self.dest.exists())


if __name__ == "__main__":
    unittest.main()
