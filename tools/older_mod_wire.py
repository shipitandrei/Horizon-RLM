#!/usr/bin/env python3
"""The patch crates horizon-pe-patch made, built into a program of a staged source with Cargo.

    older_mod_wire.py SOURCE PATCH PACKAGE FEATURES

SOURCE is the staged source the program is built from. PATCH is horizon-pe-patch's folder: its
plan.json, and the crates in patch-applied/ (after horizon-mixins) or, with no mixin row,
patch-workspace/. PACKAGE is the program's package folder in SOURCE (crates/horizon-game for the
desktop, crates/horizon-ios-game for the iPhone). FEATURES are the game crate's features the program
builds it with, comma-separated: the copies are the game's code, and their `#[cfg(feature)]` must
read as the game's do.

Each crate goes to SOURCE/native-patches/<name>, as a workspace member that depends on the crates
its code names (the game's own by path, the others as the game crate has them). The program
depends on each, and gets `pe_patches.rs`: the copies' installs, which it hands to
`horizon_client::entry::installed` before any mod is loaded. Every step is checked: a source that
is not what this expects is refused by name, never guessed at.
"""
import json
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

IDENT = re.compile(r'\b([A-Za-z_][A-Za-z0-9_]*)\s*::')
USED = re.compile(r'\buse\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:as\b|;)')
EXTERN = re.compile(r'\bextern\s+crate\s+([A-Za-z_][A-Za-z0-9_]*)')
DESKTOP_START = 'let startup = horizon_client::entry::prepare();'
IOS_START = 'let (entries, slots, native) = crate::built_mods::built();'


def mirror_globs(text, original, own):
    """A lower crate's patch mirrors that crate's modules with what they define, not what they
    re-export (`crate::text` of horizon_client_lib is a `pub use`): each mirror module, and the
    root, also re-exports its original module whole (`pub use ::horizon_client_lib::lan::hub::*`),
    which the names the mirror defines shadow. Mirror modules are the generator's `pub mod NAME {`
    outside any module of a mod's own (`own`, which the mod's code declares as it likes)."""
    out, i, depth, stack, inserts = [], 0, 0, [], []
    n = len(text)
    while i < n:
        c = text[i]
        if text.startswith('//', i):
            j = text.find('\n', i)
            i = n if j < 0 else j
            continue
        if text.startswith('/*', i):
            j = text.find('*/', i + 2)
            i = n if j < 0 else j + 2
            continue
        m = re.match(r'b?r(#*)"', text[i:i + 12])
        if m and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == '_')):
            close = '"' + m.group(1)
            j = text.find(close, i + len(m.group(0)))
            i = n if j < 0 else j + len(close)
            continue
        if c == '"':
            i += 1
            while i < n and text[i] != '"':
                i += 2 if text[i] == '\\' else 1
            i += 1
            continue
        if c == "'":
            if i + 1 < n and text[i + 1] == '\\':
                j = text.find("'", i + 2)
                i = n if j < 0 else j + 1
                continue
            if i + 2 < n and text[i + 2] == "'":
                i += 3
                continue
            i += 1
            continue
        if c == '{':
            depth += 1
            head = re.search(r'(pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*$', text[max(0, i - 120):i])
            foreign = bool(stack) and stack[-1][2]
            if head:
                name = head.group(2)
                mirror = head.group(1) is not None and head.group(1).strip() == 'pub' \
                    and name not in own and not name.startswith('__') and not foreign
                stack.append((depth, name, not mirror))
                if mirror:
                    path = '::'.join(s[1] for s in stack)
                    inserts.append((i + 1, f' #[allow(unused_imports)] pub use ::{original}::{path}::*; '))
            i += 1
            continue
        if c == '}':
            if stack and stack[-1][0] == depth:
                stack.pop()
            depth -= 1
            i += 1
            continue
        i += 1
    for at, insert in sorted(inserts, reverse=True):
        text = text[:at] + insert + text[at:]
    return text + f'\n#[allow(unused_imports)]\npub use ::{original}::*;\n'


def fail(why):
    sys.exit(f'older_mod_wire: {why}')


def toml_value(value):
    if isinstance(value, str):
        return json.dumps(value)
    if isinstance(value, bool):
        return 'true' if value else 'false'
    if isinstance(value, list):
        return '[' + ', '.join(toml_value(v) for v in value) + ']'
    if isinstance(value, dict):
        return '{ ' + ', '.join(f'{k} = {toml_value(v)}' for k, v in value.items()) + ' }'
    return str(value)


def main():
    if len(sys.argv) != 5:
        fail(__doc__)
    source, patch = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    package = source / sys.argv[3]
    features = [f for f in sys.argv[4].split(',') if f]
    plan = json.loads((patch / 'plan.json').read_text(encoding='utf-8'))
    built = patch / ('patch-applied' if plan['mixins'] else 'patch-workspace')

    # Every package of the workspace by its library's name, and the game crate's own dependencies.
    metadata = json.loads(subprocess.run(
        ['cargo', 'metadata', '--format-version', '1', '--no-deps', '--offline'],
        cwd=source, check=True, capture_output=True, text=True).stdout)
    local = {}
    client = None
    for p in metadata['packages']:
        for target in p['targets']:
            if 'lib' in target['kind'] or 'rlib' in target['kind'] or 'proc-macro' in target['kind']:
                local[target['name'].replace('-', '_')] = Path(p['manifest_path']).parent
        if p['name'] == 'horizon-client':
            client = p
    if client is None:
        fail('the workspace has no horizon-client')
    known_features = sorted(client['features'])
    for feature in features:
        if feature not in known_features:
            fail(f'horizon-client has no feature {feature}')
    outside = {}
    for dep in client['dependencies']:
        if dep.get('path') or dep['kind'] not in (None, 'normal'):
            continue
        name = (dep.get('rename') or dep['name']).replace('-', '_')
        spec = {'package': dep['name'], 'version': dep['req']}
        if dep.get('features'):
            spec['features'] = dep['features']
        if not dep.get('uses_default_features', True):
            spec['default-features'] = False
        outside[name] = spec

    patches = source / 'native-patches'
    if patches.exists():
        fail(f'{patches} is there already: wire a fresh copy')
    names = plan['crates']
    for name in names:
        lib = built / name / 'src' / 'lib.rs'
        if not lib.is_file():
            fail(f'{lib} is missing')
        text = lib.read_text(encoding='utf-8')
        # The mods' own modules are in the patch crates, not where the mods' code names them
        # (`horizon_client::extras_hud::waymap_minimap`): that code names them where they are.
        for module in plan.get('modules', []):
            crates = [module['crate']] + (['horizon_client'] if module['crate'] == 'horizon_client_lib' else [])
            parts = ([module['path']] if module['path'] else []) + [module['name']]
            tail = r'\s*::\s*'.join(re.escape(p) for part in parts for p in part.split('::'))
            for crate in crates:
                text = re.sub(r'(?<![\w:])(?:::\s*)?' + crate + r'\s*::\s*' + tail + r'\b',
                              f"::{module['patch']}::{'::'.join(parts)}", text)
        # A lower crate's mirror re-exports what its original modules re-export.
        if name.startswith('horizon_patch_'):
            own = {m['name'] for m in plan.get('modules', [])}
            text = mirror_globs(text, 'horizon_' + name[len('horizon_patch_'):], own)
        # A patch crate names itself by its name too (its helpers' imports do).
        text += f'\nextern crate self as {name};\n'
        lib.write_text(text, encoding='utf-8')
        used = set(IDENT.findall(text)) | set(EXTERN.findall(text)) | set(USED.findall(text))
        deps = []
        for crate in sorted(used):
            if crate == name or crate in ('crate', 'self', 'super', 'std', 'core', 'alloc'):
                continue
            if crate in names:
                deps.append(f'{crate} = {{ path = "../{crate}" }}')
                continue
            if crate in local:
                path = Path(shutil.os.path.relpath(local[crate], patches / name)).as_posix()
                manifest = tomllib.loads((local[crate] / 'Cargo.toml').read_text(encoding='utf-8'))
                package_name = manifest['package']['name']
                # Cargo finds a path dependency by its package's own name, dashes and all. No
                # feature of its own: the game turns on what it needs, and one more would make
                # Cargo compile that crate and all above it again.
                deps.append(f'{crate} = {{ package = "{package_name}", path = "{path}", default-features = false }}')
            elif crate in outside:
                spec = {'package': outside[crate]['package'], 'version': outside[crate]['version'],
                        'default-features': False}
                deps.append(f'{crate} = {toml_value(spec)}')
        # The game crate with the program's features, so the copies read them as the game does.
        rel = Path(shutil.os.path.relpath(local['horizon_client'], patches / name)).as_posix()
        deps = [d for d in deps if not d.startswith('horizon_client ')]
        deps.append(f'horizon_client = {{ package = "horizon-client", path = "{rel}", default-features = false, '
                    f'features = {toml_value(features)} }}')
        # The game crate's features as it declares them, what each turns on among its own kept, so
        # that the same set is on here as in the game crate.
        declared = client['features']
        feature_lines = [f'default = {toml_value(features)}'] + [
            f'{toml_value(f)} = {toml_value([x for x in declared[f] if x in declared])}'
            for f in known_features if f != 'default']
        out = patches / name
        shutil.copytree(built / name, out)
        (out / 'Cargo.toml').write_text(
            f'[package]\nname = "{name}"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
            f'[lib]\npath = "src/lib.rs"\n\n[dependencies]\n' + '\n'.join(deps) + '\n\n'
            '[features]\n' + '\n'.join(feature_lines) + '\n', encoding='utf-8')
        print(f'older_mod_wire: {name}: depends on {", ".join(sorted(d.split(" ")[0] for d in deps))}')

    # The crates join the workspace.
    root = source / 'Cargo.toml'
    text = root.read_text(encoding='utf-8')
    if text.count('members = [') != 1:
        fail(f'{root} has no single members list')
    root.write_text(text.replace('members = [', 'members = [\n    "native-patches/*",', 1), encoding='utf-8')

    # The program depends on them, and installs their copies before any mod is loaded.
    manifest = package / 'Cargo.toml'
    text = manifest.read_text(encoding='utf-8')
    ios = 'horizon-ios-game' in package.name
    head = "[target.'cfg(target_os = \"ios\")'.dependencies]\n" if ios else '[dependencies]\n'
    if text.count(head) != 1:
        fail(f'{manifest} has no single {head.strip()}')
    lines = ''.join(f'{n} = {{ path = "../../native-patches/{n}" }}\n' for n in names)
    manifest.write_text(text.replace(head, head + lines, 1), encoding='utf-8')
    installs = ''.join(
        f'        ({json.dumps(i["target"])}, &[{", ".join(json.dumps(m) for m in i["mods"])}], {i["install"]}),\n'
        for i in plan['installs'])
    (package / 'src' / 'pe_patches.rs').write_text(
        '//! The game functions the older-format mods patch, installed in their slots before any mod is\n'
        '//! loaded (tools/older_mod_wire.py).\n\n'
        '/// Each copy\'s function, the mods that asked for it, and whether it went in.\n'
        'pub fn installs() -> Vec<(&\'static str, &\'static [&\'static str], bool)> {\n'
        f'    vec![\n{installs}    ]\n}}\n', encoding='utf-8')
    if ios:
        # RLMLauncher links horizon-ios-game as a static library, so its crate root is lib.rs
        # (main.rs is only the standalone executable shim). Keep the install module in that root.
        program = package / 'src' / 'lib.rs'
        app = package / 'src' / 'app.rs'
        text = program.read_text(encoding='utf-8')
        marker = '#[cfg(target_os = "ios")]\nmod built_mods;\n'
        if text.count(marker) != 1:
            fail(f'{program} no longer has: {marker!r}')
        program.write_text(text.replace(marker, marker + '#[cfg(target_os = "ios")]\nmod pe_patches;\n', 1),
                           encoding='utf-8')
        text = app.read_text(encoding='utf-8')
        if text.count(IOS_START) != 1:
            fail(f'{app} no longer has: {IOS_START}')
        app.write_text(text.replace(
            IOS_START, 'horizon_client::entry::installed(&crate::pe_patches::installs());\n            ' + IOS_START, 1),
            encoding='utf-8')
    else:
        lib = package / 'src' / 'lib.rs'
        text = lib.read_text(encoding='utf-8')
        if text.count(DESKTOP_START) != 1:
            fail(f'{lib} no longer has: {DESKTOP_START}')
        text = text.replace(DESKTOP_START,
                            'horizon_client::entry::installed(&pe_patches::installs());\n    ' + DESKTOP_START, 1)
        text = text.replace('#![forbid(unsafe_code)]\n', '#![forbid(unsafe_code)]\n\nmod pe_patches;\n', 1)
        lib.write_text(text, encoding='utf-8')
    print(f'older_mod_wire: {len(names)} patch crate(s), {len(plan["installs"])} install(s) in {package.name}')


if __name__ == '__main__':
    main()
