#!/usr/bin/env python3
"""Classify releases, stage module.prop, and generate the official KernelSU feed."""

import json
from pathlib import Path
import re
import sys
from zipfile import BadZipFile, ZipFile


REPO = "gkeyes/uclone-slices"
RELEASES = f"https://github.com/{REPO}/releases"
UPDATE_JSON = f"{RELEASES}/latest/download/update.json"
TAG = r"v(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"
APK_PACKAGE = re.compile(
    r"package: name='com\.uclone\.slices\.v2' versionCode='([0-9]+)' versionName='([^']+)'(?: .*)?"
)


def release_tag(event, ref):
    match = re.fullmatch(rf"refs/tags/({TAG})", ref)
    return match[1] if event == "push" and match else ""


def tag_version(tag):
    if not re.fullmatch(TAG, tag):
        raise ValueError(f"not a stable release tag: {tag!r}")
    return tag[1:]


def module_properties(data):
    if b"\r" in data or b"\0" in data:
        raise ValueError("module.prop must be UTF-8 with LF line endings")
    properties = {}
    for line in data.decode("utf-8").split("\n"):
        if not line or line.startswith("#"):
            continue
        key, sep, value = line.partition("=")
        if not sep or not re.fullmatch(r"[A-Za-z][A-Za-z0-9._-]*", key) or key in properties:
            raise ValueError(f"invalid or duplicate module.prop key: {key!r}")
        properties[key] = value
    if properties.get("id") != "uclone-slices-v2":
        raise ValueError("unexpected module id")
    return properties


def stage_properties(source, target, tag):
    data = Path(source).read_bytes()
    properties = module_properties(data)
    if "updateJson" in properties:
        raise ValueError("updateJson must not be present in the source module.prop")
    if tag:
        if properties.get("version") != tag_version(tag):
            raise ValueError("release tag does not match module.prop version")
        data = data.rstrip(b"\n") + f"\nupdateJson={UPDATE_JSON}\n".encode("utf-8")
    Path(target).write_bytes(data)


def update_metadata(tag, sha, delivery, notes_dir, badging, *, candidate=False):
    version = tag_version(tag)
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("expected the full lowercase commit SHA")
    delivery = Path(delivery)
    basename = f"{version}-{sha}"
    if not (delivery / f"uclone-slices-manager-{basename}.apk").is_file():
        raise ValueError("missing SHA-pinned Manager APK")
    zip_name = f"uclone-slices-kernelsu-{basename}.zip"
    with ZipFile(delivery / zip_name) as archive:
        if archive.namelist().count("module.prop") != 1:
            raise ValueError("ZIP must contain exactly one root module.prop")
        properties = module_properties(archive.read("module.prop"))
    if (properties.get("version") != version or properties.get("runtimeBuildId") != version
            or properties.get("updateJson") != (None if candidate else UPDATE_JSON)):
        raise ValueError("ZIP module.prop does not match the stable tag and official update source")
    code = properties.get("versionCode", "")
    if not re.fullmatch(r"[1-9][0-9]{0,9}", code) or int(code) > 2**31 - 1:
        raise ValueError("invalid module versionCode: expected a positive 32-bit integer")
    packages = [line for line in badging.splitlines() if line.startswith("package:")]
    apk = APK_PACKAGE.fullmatch(packages[0]) if len(packages) == 1 else None
    if not apk or apk.groups() != (code, version):
        raise ValueError("Manager APK version/versionCode does not match module.prop")
    for permission in ("android.permission.INTERNET", "android.permission.REQUEST_INSTALL_PACKAGES"):
        if (f"'{permission}'" in badging) == candidate:
            raise ValueError(f"unexpected APK update permission state: {permission}")
    notes_name = f"{tag}.md"
    if not (Path(notes_dir) / notes_name).read_text(encoding="utf-8").strip():
        raise ValueError("release notes are empty")
    if candidate:
        return None  # Verify real candidate files without producing an installable update feed.
    return {
        "version": version,
        "versionCode": int(code),
        "zipUrl": f"{RELEASES}/download/{tag}/{zip_name}",
        "changelog": f"https://raw.githubusercontent.com/{REPO}/{sha}/docs/releases/{notes_name}",
    }


def main(args):
    if len(args) == 3 and args[0] == "tag":
        print(release_tag(*args[1:]), end="")
    elif len(args) == 4 and args[0] == "stage":
        stage_properties(*args[1:])
    elif len(args) == 5 and args[0] == "update":
        data = update_metadata(*args[1:], badging=sys.stdin.read())
        print(json.dumps(data, indent=2))
    elif len(args) == 5 and args[0] == "candidate":
        update_metadata(*args[1:], badging=sys.stdin.read(), candidate=True)
    else:
        raise ValueError("expected tag EVENT REF, stage SOURCE TARGET TAG, or update/candidate TAG SHA DELIVERY NOTES_DIR")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (ValueError, OSError, BadZipFile) as error:
        sys.exit(f"KernelSU release metadata: {error}")
