import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import ios_native_mods as native_mods


class LegacyRegistryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.index = json.loads(
            (Path(__file__).resolve().parents[1] / "packaging/ios/registry/index.json")
            .read_text(encoding="utf-8")
        )
        cls.registry = native_mods.native(cls.index)

    def test_archived_registry_adds_removed_older_format_mods(self):
        self.assertIn("viahorizon", self.registry)
        self.assertIn("simple_voice_chat", self.registry)
        self.assertEqual(self.registry["viahorizon"][1][0]["version"], "0.8.8-dev")

    def test_live_index_versions_are_preferred_but_archived_versions_remain_available(self):
        project = {
            "id": "viahorizon",
            "kind": "native-mod",
            "versions": [{
                "version": "9.9.9",
                "game": native_mods.GAME,
                "file": {"url": "https://example.invalid/new.hnmod"},
            }],
        }
        merged = native_mods.native({"projects": [project]})
        versions = [v["version"] for v in merged["viahorizon"][1]]
        self.assertEqual(versions[0], "9.9.9")
        self.assertIn("0.8.8-dev", versions)

    def test_fetch_accepts_exact_id_version_and_checks_bundle_manifest(self):
        mod_id = "viahorizon"
        version = self.registry[mod_id][1][0]["version"]
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("horizon-native.json", json.dumps({"id": mod_id, "version": version}))
            zf.writestr(
                f"mixins/{mod_id}/horizon-mixin.toml",
                f'[mod]\nid = "{mod_id}"\nversion = "{version}"\n',
            )
            zf.writestr(f"mixins/{mod_id}/src/lib.rs", "pub fn legacy_fixture() {}\n")
        data = archive.getvalue()
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp) / "native"
            with patch.object(native_mods, "download", return_value=data):
                report = native_mods.fetch(self.index, out, [f"{mod_id}@{version}"])
            self.assertEqual(report["refused"], [])
            self.assertEqual(report["fetched"][0]["version"], version)
            self.assertTrue((out / "bundles" / mod_id / "horizon-mixin.toml").is_file())

    def test_fetch_can_choose_archived_version_when_live_index_has_newer_version(self):
        mod_id = "viahorizon"
        version = "0.8.8-dev"
        live = {
            "projects": [{
                "id": mod_id,
                "kind": "native-mod",
                "versions": [{
                    "version": "9.9.9",
                    "game": native_mods.GAME,
                    "file": {"url": "https://example.invalid/9.9.9.hnmod"},
                }],
            }],
        }
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("horizon-native.json", json.dumps({"id": mod_id, "version": version}))
            zf.writestr(
                f"mixins/{mod_id}/horizon-mixin.toml",
                f'[mod]\nid = "{mod_id}"\nversion = "{version}"\n',
            )
            zf.writestr(f"mixins/{mod_id}/src/lib.rs", "pub fn archived_fixture() {}\n")
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp) / "native"
            with patch.object(native_mods, "download", return_value=archive.getvalue()):
                report = native_mods.fetch(live, out, [f"{mod_id}@{version}"])
            self.assertEqual(report["refused"], [])
            self.assertEqual(report["fetched"][0]["version"], version)

    def test_fetch_refuses_an_unlisted_version_before_download(self):
        mod_id = "viahorizon"
        with tempfile.TemporaryDirectory() as temp:
            with patch.object(native_mods, "download") as download:
                report = native_mods.fetch(self.index, Path(temp) / "native", [f"{mod_id}@99.99"])
            download.assert_not_called()
            self.assertEqual(report["fetched"], [])
            self.assertIn("no version 99.99", report["refused"][0]["why"])


if __name__ == "__main__":
    unittest.main()
