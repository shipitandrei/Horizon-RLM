#!/usr/bin/env python3
"""The functions the older-format mods patch, as a list for the staging pass (HORIZON_PE_SLOTS).

    older_mod_slots.py CATALOG BUNDLES > slots.txt

BUNDLES holds one folder a mod, each with a horizon-mixin.toml, already pointed at where things are
in this source (packaging/android/native_mod_adapt.py). A row names its function (`target`), or an
old hook by its name (`hook = "frame"`), which CATALOG resolves: the hooks' list horizon-materialize
wrote (`native-hooks.json`). Only these functions get a slot: a slot costs every call of its
function a check, so a function no mod patches gets none.
"""
import json
import sys
import tomllib
from pathlib import Path


def main():
    catalog, bundles = Path(sys.argv[1]), Path(sys.argv[2])
    hooks = {(h['name'], h['version']): h['target']
             for h in json.loads(catalog.read_text(encoding='utf-8'))['hooks']}
    targets, unknown, mods = set(), [], 0
    for manifest in sorted(bundles.glob('*/horizon-mixin.toml')):
        mods += 1
        for row in tomllib.loads(manifest.read_text(encoding='utf-8')).get('injection', []):
            target = row.get('target') or hooks.get((row.get('hook'), row.get('hook_version', 1)))
            if target:
                targets.add(target)
            else:
                unknown.append(f"{manifest.parent.name}: hook {row.get('hook')} {row.get('hook_version', 1)}")
    for target in sorted(targets):
        print(target)
    print(f'older_mod_slots: {len(targets)} functions patched by {mods} mods', file=sys.stderr)
    for line in unknown:
        print(f'  not in the hooks list: {line}', file=sys.stderr)
    if unknown:
        sys.exit(1)


if __name__ == '__main__':
    main()
