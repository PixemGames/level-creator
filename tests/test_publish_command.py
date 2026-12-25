"""Exercise the release version policy and tag push without network access."""
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("publish", ROOT / "scripts/publish.py")
publish = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(publish)


class PublishTests(unittest.TestCase):
    def test_automatic_patch_uses_the_higher_baseline(self):
        self.assertEqual(publish.select_version(None, "0.1.1", {"v0.1.0"}, set()), "0.1.2")
        self.assertEqual(publish.select_version(None, "0.1.1", {"v0.2.9"}, set()), "0.2.10")

    def test_manual_version_can_match_unpublished_source_or_be_higher(self):
        for version in ("0.1.1", "0.2.0"):
            self.assertEqual(publish.select_version(version, "0.1.1", {"v0.1.0"}, set()), version)

    def test_rejects_invalid_old_and_existing_versions(self):
        for version in ("v0.2.0", "0.2", "0.02.0", "0.2.0-rc.1", "0.2.0+build", "0.1.0"):
            with self.subTest(version=version), self.assertRaises(ValueError):
                publish.select_version(version, "0.1.1", {"v0.1.0"}, set())
        for version in ("0.2.0", "0.2.2", "0.3.0"):
            with self.subTest(version=version), self.assertRaises(ValueError):
                publish.select_version(version, "0.1.1", {"v0.2.2"}, {"v0.3.0"})

    def test_standalone_check_runs_strict_clippy_without_publishing(self):
        with patch.object(sys, "argv", ["publish.py", "--check"]), patch.object(publish, "run") as run, patch.object(publish, "capture") as capture:
            publish.main()
        capture.assert_not_called()
        self.assertTrue(all(call.args[0] in {"rustup", "rustc", "cargo"} for call in run.call_args_list))
        run.assert_any_call("cargo", "+stable", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings")

    def test_failed_clippy_preserves_versions_and_retry_pushes_one_tag(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            manifest = root / "Cargo.toml"
            manifest.write_text('[package]\nname = "level-creator"\nversion = "0.1.1"\n')
            lock = root / "Cargo.lock"
            lock.write_text('version = 4\n\n[[package]]\nname = "level-creator"\nversion = "0.1.1"\n\n[[package]]\nname = "other"\nversion = "0.1.1"\n')

            def capture(*command):
                if command[:3] == ("git", "remote", "get-url"):
                    return "https://github.com/PixemGames/level-creator.git"
                if command[:2] == ("gh", "api"):
                    return "v0.1.0\tfalse\tfalse\nv0.4.0\ttrue\tfalse\nv1.0.0-rc.1\tfalse\ttrue"
                if command == ("git", "rev-parse", "HEAD"):
                    return "test-commit"
                if command[:2] in (("git", "status"), ("git", "ls-remote")):
                    return ""
                self.fail(f"Unexpected command: {command}")

            def fail_clippy(*command):
                if "clippy" in command and command[0] == "cargo":
                    raise subprocess.CalledProcessError(101, command)

            before = manifest.read_bytes(), lock.read_bytes()
            with patch.object(publish, "ROOT", root), patch.object(publish, "capture", side_effect=capture), patch.object(publish, "run") as run:
                run.side_effect = fail_clippy
                with self.assertRaises(subprocess.CalledProcessError):
                    publish.publish(None)
                self.assertEqual((manifest.read_bytes(), lock.read_bytes()), before)
                for call in run.call_args_list:
                    self.assertNotIn(call.args[:2], [("git", "add"), ("git", "commit"), ("git", "tag"), ("git", "push")])
                run.reset_mock(side_effect=True)
                publish.publish(None)
            self.assertIn('version = "0.1.2"', manifest.read_text())
            self.assertIn('name = "level-creator"\nversion = "0.1.2"', lock.read_text())
            self.assertIn('name = "other"\nversion = "0.1.1"', lock.read_text())
            pushes = [call.args for call in run.call_args_list if call.args[:2] == ("git", "push")]
            self.assertEqual(pushes, [("git", "push", "--atomic", "origin", "HEAD:refs/heads/main", "HEAD:refs/tags/v0.1.2")])


if __name__ == "__main__":
    unittest.main()
