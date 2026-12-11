import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def load_tool(name):
    path = ROOT / "tools" / name
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


base_tool = load_tool("older_mod_base.py")


class OlderModBaseTests(unittest.TestCase):
    def test_test_only_module_declaration_is_guarded(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "crates/example/src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text("pub mod tests;\n")
            (source / "tests.rs").write_text("#![cfg(test)]\nfn fixture() {}\n")
            self.assertEqual(base_tool.mark_test_modules(root), 1)
            self.assertEqual((source / "lib.rs").read_text(), "#[cfg(test)]\npub mod tests;\n")

    def test_lower_crate_target_gets_replaceable_attribute(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "crates/horizon-protocol/src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text("pub mod codec;\n")
            (source / "codec.rs").write_text("pub fn decode_packet() -> bool { true }\n")
            marked = base_tool.mark_lower_targets(root, ["horizon_protocol::codec::decode_packet"])
            self.assertEqual(len(marked), 1)
            self.assertIn("#[horizon_mod_api_macros::replaceable]", (source / "codec.rs").read_text())


class OlderModSlotsTests(unittest.TestCase):
    def test_targets_and_named_hooks_are_resolved_and_sorted(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            bundles = root / "bundles"
            mod = bundles / "fixture"
            mod.mkdir(parents=True)
            (mod / "horizon-mixin.toml").write_text(
                '[mod]\nid = "fixture"\nversion = "1.0.0"\n\n'
                '[[injection]]\ntarget = "horizon_client::game::z_target"\n\n'
                '[[injection]]\nhook = "frame"\nhook_version = 1\n'
            )
            hooks = root / "hooks.json"
            hooks.write_text(json.dumps({"hooks": [{
                "name": "frame", "version": 1, "target": "horizon_client::game::a_target"
            }]}))
            result = subprocess.run(
                [sys.executable, str(ROOT / "tools/older_mod_slots.py"), str(hooks), str(bundles)],
                check=True, capture_output=True, text=True,
            )
            self.assertEqual(result.stdout.splitlines(), [
                "horizon_client::game::a_target", "horizon_client::game::z_target"
            ])


if __name__ == "__main__":
    unittest.main()
