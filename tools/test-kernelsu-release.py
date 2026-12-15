#!/usr/bin/env python3
"""Offline release metadata tests using fake delivery assets and AAPT2 output."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile


SCRIPT = Path(__file__).with_name("kernelsu-release.py")
TAG = "v1.2.3"
SHA = "0123456789abcdef0123456789abcdef01234567"
ZIP_NAME = f"uclone-slices-kernelsu-1.2.3-{SHA}.zip"
SOURCE = "id=uclone-slices-v2\nversion=1.2.3\nversionCode=39\nruntimeBuildId=1.2.3\n"
STABLE = SOURCE + "updateJson=https://github.com/gkeyes/uclone-slices/releases/latest/download/update.json\n"
CANDIDATE = "package: name='com.uclone.slices.v2' versionCode='39' versionName='1.2.3' platformBuildVersionName='17'\nsdkVersion:'29'\n"
BADGING = (CANDIDATE + "uses-permission: name='android.permission.INTERNET'\n"
           + "uses-permission: name='android.permission.REQUEST_INSTALL_PACKAGES'\n")


def cli(*args, stdin=""):
    return subprocess.run([sys.executable, SCRIPT, *args], input=stdin, text=True, capture_output=True)


class KernelSuReleaseTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.notes = self.root / "notes"
        self.notes.mkdir()
        (self.notes / f"{TAG}.md").write_text("# Release notes\n", encoding="utf-8")
        (self.root / f"uclone-slices-manager-1.2.3-{SHA}.apk").touch()

    def assert_ok(self, result):
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def assert_rejected(self, result):
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertIn("KernelSU release metadata:", result.stderr)

    def write_zip(self, properties, filename=ZIP_NAME):
        with ZipFile(self.root / filename, "w") as archive:
            archive.writestr("module.prop", properties)

    def update(self, tag=TAG, sha=SHA, badging=BADGING):
        return cli("update", tag, sha, self.root, self.notes, stdin=badging)

    def test_event_and_tag_gate(self):
        stable_ref = f"refs/tags/{TAG}"
        self.assertEqual(self.assert_ok(cli("tag", "push", stable_ref)), TAG)
        excluded_refs = [
            ("workflow_dispatch", stable_ref), ("pull_request", stable_ref),
            ("push", "refs/heads/main"), ("push", f"refs/heads/{TAG}"),
            ("push", TAG),
        ]
        invalid_tags = ["v1.2.3-rc.1", "v1.2.3+build", "v1.2", "v1.2.3.4", "v01.2.3", "v1.2.3\n", "v１.2.3"]
        excluded_refs.extend(("push", f"refs/tags/{tag}") for tag in invalid_tags)
        for event, ref in excluded_refs:
            with self.subTest(event=event, ref=ref):
                self.assertEqual(self.assert_ok(cli("tag", event, ref)), "")

    def test_stage_only_stable_build(self):
        source, target = self.root / "source.prop", self.root / "staged.prop"
        source.write_text(SOURCE, encoding="utf-8")
        self.assert_ok(cli("stage", source, target, ""))
        self.assertEqual(target.read_text(encoding="utf-8"), SOURCE)
        self.assert_ok(cli("stage", source, target, TAG))
        self.assertEqual(target.read_text(encoding="utf-8"), STABLE)
        self.assertEqual(source.read_text(encoding="utf-8"), SOURCE)
        for tag in ("v1.2.3-rc.1", "v1.2.4"):
            self.assert_rejected(cli("stage", source, target, tag))
        source.write_text(STABLE, encoding="utf-8")
        self.assert_rejected(cli("stage", source, target, ""))

    def test_update_has_exact_release_fields(self):
        self.write_zip(STABLE)
        result = json.loads(self.assert_ok(self.update()))
        self.assertEqual(result, {
            "version": "1.2.3",
            "versionCode": 39,
            "zipUrl": f"https://github.com/gkeyes/uclone-slices/releases/download/{TAG}/{ZIP_NAME}",
            "changelog": f"https://raw.githubusercontent.com/gkeyes/uclone-slices/{SHA}/docs/releases/{TAG}.md",
        })
        self.assertIs(type(result["versionCode"]), int)

    def test_candidate_has_no_feed_or_update_permissions(self):
        def check(badging):
            return cli("candidate", TAG, SHA, self.root, self.notes, stdin=badging)

        self.write_zip(SOURCE)
        self.assertEqual(self.assert_ok(check(CANDIDATE)), "")
        self.assert_rejected(check(BADGING))
        self.write_zip(STABLE)
        self.assert_rejected(check(CANDIDATE))
        self.assert_rejected(self.update(badging=CANDIDATE))

    def test_rejects_mixed_or_invalid_module_metadata(self):
        for properties in (
            SOURCE, STABLE.replace("releases/latest", "releases/tag/v1.2.3"),
            STABLE.replace("1.2.3", "1.2.4"), STABLE.replace("39", "40"),
            STABLE.replace("runtimeBuildId=1.2.3", "runtimeBuildId=1.2.2"),
            STABLE.replace("39", "39.0"), STABLE.replace("39", "2147483648"),
            STABLE + "versionCode=39\n", STABLE.replace("uclone-slices-v2", "unrelated"),
        ):
            with self.subTest(properties=properties):
                self.write_zip(properties)
                self.assert_rejected(self.update())

    def test_rejects_mixed_delivery_inputs(self):
        self.write_zip(STABLE, ZIP_NAME.replace(SHA, "0" * 40))
        self.assert_rejected(self.update())
        self.write_zip(STABLE)
        self.assert_rejected(self.update(badging=BADGING.replace("1.2.3", "1.2.4")))
        self.assert_rejected(self.update(sha=SHA[:7]))
        self.assert_rejected(self.update(tag="v1.2.3-rc.1"))
        (self.notes / f"{TAG}.md").write_text("\n", encoding="utf-8")
        self.assert_rejected(self.update())


if __name__ == "__main__":
    unittest.main()
