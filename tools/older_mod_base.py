#!/usr/bin/env python3
"""The game prepared for older-format mods built without compiling the game again.

    older_mod_base.py CHECKOUT BASE BUNDLES TOOLS OUT

Run once per release; what it leaves is built and kept. CHECKOUT is the release's checkout (its
HEAD is read); BASE a folder to make; BUNDLES the bundles of every older mod a build may take
(tools/ios_native_mods.py fetch); TOOLS holds horizon-materialize and horizon-stage built from the
same commit. OUT receives what a mod build reads beside the kept game:

  OUT/source/          the source the patched functions are copied from (BASE before the staging
                       pass, which its function index describes)
  OUT/native-hooks.json  the old hooks' list, by which a bundle's row may name its function
  OUT/slots.txt        the functions the bundles patch: the only ones that get a slot

Steps, in this order, each refused by name if the source is not what it expects:
  1. the commit's files (no links), with HORIZON's module declarations written out
     (horizon-materialize), as packaging/ios/native_stage.sh does;
  2. the bundles pointed at where things are (packaging/android/native_mod_adapt.py), and the
     Android-only statements of the functions they patch left out (native_stage_cfg.py);
  3. what a crate of its own can't reach made reachable, without changing what the game does: a
     module whose file is test-only (`#![cfg(test)]`) declared test-only where it is declared,
     every item of the crates a patched function may be in `pub` (horizon-pe-widen), and a
     `thread_local!` static of the game crate `pub` (a macro declares it); the lower crates'
     functions the mods patch marked replaceable; the game crate's rule against unsafe code (off
     Android) goes, as the slots' code is unsafe;
  4. the staging pass with slots on the bundles' functions only (HORIZON_PE_SLOTS).
"""
import json
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

FORBID = '#![cfg_attr(not(target_os = "android"), deny(unsafe_code))]'
DECLARED = re.compile(r'^(\s*)(#\[path\s*=\s*"([^"]+)"\]\s*\n?\s*)?((?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;)', re.M)
LOCAL = re.compile(r'\bpub\((?:super|crate|in [^)]*|self)\)\s+static\b')


def fail(why):
    sys.exit(f'older_mod_base: {why}')


def run(command, **kwargs):
    done = subprocess.run(command, capture_output=True, text=True, **kwargs)
    if done.returncode != 0:
        fail(f'{" ".join(map(str, command))}:\n{done.stdout[-3000:]}\n{done.stderr[-3000:]}')
    return done.stdout + done.stderr


def test_only(path):
    try:
        text = path.read_text(encoding='utf-8')
    except OSError:
        return False
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith('//'):
            continue
        return line.replace(' ', '') == '#![cfg(test)]'
    return False


def mark_test_modules(base):
    """`mod x;` of a file that is test-only, declared `#[cfg(test)]` where it is declared."""
    marked = 0
    for file in (base / 'crates').rglob('*.rs'):
        if '/target/' in file.as_posix():
            continue
        text = file.read_text(encoding='utf-8')
        if 'mod ' not in text:
            continue
        out, last = [], 0
        for m in DECLARED.finditer(text):
            indent, path_attr, path, decl, name = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5)
            before = text[max(0, m.start() - 200):m.start()]
            if re.search(r'#\[cfg\([^\]]*\)\]\s*$', before):
                continue
            if path:
                target = (file.parent / path) if not Path(path).is_absolute() else Path(path)
            else:
                folder = file.parent if file.name in ('mod.rs', 'lib.rs', 'main.rs') else file.with_suffix('')
                target = folder / f'{name}.rs'
                if not target.exists():
                    target = folder / name / 'mod.rs'
            if test_only(target):
                out.append(text[last:m.start()])
                out.append(f'{indent}#[cfg(test)]\n{m.group(0)[len(indent):] if indent else m.group(0)}')
                last = m.end()
                marked += 1
        if last:
            out.append(text[last:])
            file.write_text(''.join(out), encoding='utf-8')
    return marked


def widen_thread_locals(base):
    """A game crate's `thread_local!` static made `pub`, which a crate of its own can then name."""
    widened = 0
    for file in (base / 'crates/horizon-client/src').rglob('*.rs'):
        text = file.read_text(encoding='utf-8')
        if 'thread_local!' not in text:
            continue
        out, pos = [], 0
        for m in re.finditer(r'thread_local!\s*\{', text):
            depth, i = 1, m.end()
            while depth and i < len(text):
                depth += {'{': 1, '}': -1}.get(text[i], 0)
                i += 1
            block = text[m.end():i]
            new = LOCAL.sub('pub static', block)
            widened += len(LOCAL.findall(block))
            out.append(text[pos:m.end()])
            out.append(new)
            pos = i
        out.append(text[pos:])
        new_text = ''.join(out)
        if new_text != text:
            file.write_text(new_text, encoding='utf-8')
    return widened


def code_only(text):
    """`text` with its comments and string and character literals blanked, newlines kept: what is
    left of it is code, so a brace or a word found in it is code's."""
    out = list(text)
    i, n = 0, len(text)

    def blank(a, b):
        for k in range(a, min(b, n)):
            if out[k] != '\n':
                out[k] = ' '

    while i < n:
        c = text[i]
        if text.startswith('//', i):
            j = text.find('\n', i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
            continue
        if text.startswith('/*', i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith('/*', j):
                    depth, j = depth + 1, j + 2
                elif text.startswith('*/', j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        m = re.match(r'b?r(#*)"', text[i:i + 12])
        if m and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == '_')):
            close = '"' + m.group(1)
            j = text.find(close, i + len(m.group(0)))
            j = n if j < 0 else j + len(close)
            blank(i, j)
            i = j
            continue
        if c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == '\\' else 1
            blank(i, j + 1)
            i = j + 1
            continue
        if c == "'":
            # A character literal ('a', '\n', '\u{1F600}'), not a lifetime ('a).
            m = re.match(r"'(\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'", text[i:i + 12])
            if m:
                blank(i, i + len(m.group(0)))
                i += len(m.group(0))
                continue
        i += 1
    return ''.join(out)


def depths(code):
    """The brace depth before each character of `code`."""
    out, depth = [], 0
    for c in code:
        out.append(depth)
        if c == '{':
            depth += 1
        elif c == '}':
            depth -= 1
    return out


def block_end(code, opening):
    """The index of the brace that closes the one at `opening`."""
    depth = 0
    for k in range(opening, len(code)):
        if code[k] == '{':
            depth += 1
        elif code[k] == '}':
            depth -= 1
            if depth == 0:
                return k
    return len(code)


def plain_segments(path):
    """`a::b::Type<'_>::name` as its segments, generic arguments left out."""
    plain, depth = [], 0
    for c in path:
        if c == '<':
            depth += 1
        elif c == '>':
            depth -= 1
        elif depth == 0:
            plain.append(c)
    return [s.strip() for s in ''.join(plain).split('::') if s.strip()]


def module_region(base, krate, segments):
    """The file and the span of it that hold module `segments` of lower crate `krate`: its own
    file (`a/b.rs`, `a/b/mod.rs`), or an inline `mod` of a file above it."""
    if krate == 'horizon_client_lib':
        src, root = base / 'crates/horizon-client/src', 'client_lib.rs'
    else:
        src, root = base / 'crates' / krate.replace('_', '-') / 'src', 'lib.rs'
    for k in range(len(segments), -1, -1):
        head = segments[:k]
        candidates = [src / root] if not head else [src.joinpath(*head[:-1], head[-1] + '.rs'),
                                                     src.joinpath(*head, 'mod.rs')]
        file = next((c for c in candidates if c.is_file()), None)
        if file is None:
            continue
        text = file.read_text(encoding='utf-8')
        code = code_only(text)
        start, end = 0, len(code)
        for inner in segments[k:]:
            level = depths(code)
            found = None
            for m in re.finditer(r'\bmod\s+' + re.escape(inner) + r'\s*\{', code[start:end]):
                at = start + m.end() - 1
                if level[at] == (level[start] if start else 0):
                    found = at
                    break
            if found is None:
                return None
            start, end = found + 1, block_end(code, found)
        return file, text, code, start, end
    return None


def definitions(code, start, end, owner, name):
    """Where in `code[start:end]` the function `name` is defined: at the span's own level, or,
    with `owner`, in an inherent `impl` of the type `owner` there. The index of each `fn`."""
    level = depths(code)
    here = level[start] if start else 0
    found = []
    pattern = re.compile(r'\bfn\s+' + re.escape(name) + r'\b')
    if owner is None:
        for m in pattern.finditer(code, start, end):
            if level[m.start()] == here:
                found.append(m.start())
        return found
    for m in re.finditer(r'\bimpl\b', code[start:end]):
        at = start + m.start()
        if level[at] != here:
            continue
        opening = code.find('{', at)
        if opening < 0 or opening > end:
            continue
        header = code[at + 4:opening]
        if re.search(r'\bfor\b', header):
            continue
        header = header.split(' where ')[0].strip()
        if header.startswith('<'):
            # The impl's own generic parameters.
            depth, k = 0, 0
            for k, c in enumerate(header):
                depth += c == '<'
                depth -= c == '>'
                if depth == 0:
                    break
            header = header[k + 1:].strip()
        last = plain_segments(header)
        if not last or re.sub(r'\W', '', last[-1]) != owner:
            continue
        close = block_end(code, opening)
        for f in pattern.finditer(code, opening + 1, close):
            if level[f.start()] == level[opening] + 1:
                found.append(f.start())
    return found


def mark_lower_targets(base, targets):
    """A lower crate's function the mods patch, marked `#[horizon_mod_api_macros::replaceable]`:
    the staging pass gives a lower crate's functions a slot only when they carry it. Each is looked
    for where its path says it is (its module's file, the inherent `impl` of its type there), and
    each definition of it there is marked (a function a `cfg` gives two of has two)."""
    marked = []
    for target in targets:
        krate, _, rest = target.partition('::')
        if krate == 'horizon_client':
            continue
        if ' as ' in rest:
            # The staging pass takes the mark on a free function or an inherent method only.
            print(f'older_mod_base: {target}: the method of a trait takes no mark; not marked')
            continue
        segments = plain_segments(rest)
        name = segments[-1]
        owner = segments[-2] if len(segments) > 1 and segments[-2][:1].isupper() else None
        module = segments[:-2] if owner else segments[:-1]
        region = module_region(base, krate, module)
        if region is None:
            print(f'older_mod_base: {target}: no module {"::".join(module)} in {krate}; not marked')
            continue
        file, text, code, start, end = region
        found = definitions(code, start, end, owner, name)
        if not found:
            print(f'older_mod_base: {target}: not defined in {file.name}; not marked')
            continue
        # The mark before each definition's line (after its other attributes), the last first.
        for at in sorted(found, reverse=True):
            line = text.rfind('\n', 0, at) + 1
            indent = re.match(r'[ \t]*', text[line:]).group(0)
            if text[:line].rstrip().endswith('#[horizon_mod_api_macros::replaceable]'):
                continue
            text = text[:line] + f'{indent}#[horizon_mod_api_macros::replaceable]\n' + text[line:]
        file.write_text(text, encoding='utf-8')
        marked.append(target + (f' ({len(found)} definitions)' if len(found) > 1 else ''))
    return marked


def main():
    if len(sys.argv) != 6:
        fail(__doc__)
    checkout, base, bundles, tools, out = (Path(a).resolve() for a in sys.argv[1:])
    if base.exists() or out.exists():
        fail(f'{base} or {out} is there already')
    commit = run(['git', '-C', str(checkout), 'rev-parse', 'HEAD']).strip()
    base.mkdir(parents=True)
    archive = subprocess.run(['git', '-C', str(checkout), 'archive', '--format=tar', 'HEAD'],
                             capture_output=True, check=True).stdout
    subprocess.run(['tar', '-x', '-C', str(base)], input=archive, check=True)
    for link in [p for p in base.rglob('*') if p.is_symlink()]:
        link.unlink()
    (base / '.horizon-revision').write_text(commit + '\n', encoding='utf-8')
    run(['cargo', 'fetch', '--locked', '--manifest-path', str(base / 'Cargo.toml')])
    run([str(tools / 'horizon-materialize'), str(base)], cwd=base)
    print(run([sys.executable, str(checkout / 'packaging/android/native_mod_adapt.py'), str(base), str(bundles)])
          .count('pointed at where things went'), 'bundles adapted')
    run([sys.executable, str(checkout / 'packaging/ios/native_stage_cfg.py'), str(base), str(bundles)])
    print(mark_test_modules(base), 'test-only module declarations marked')
    print(widen_thread_locals(base), 'thread-local statics made pub')
    # Every item of the crates a mod's patched function may be in, public: the copies are
    # compiled in crates of their own, which name the game's items from outside.
    # The crates the game depends on, by the names its code may write them: an item of one of
    # those names stays as it is (a glob import would put it in front of the crate).
    metadata = json.loads(run(['cargo', 'metadata', '--format-version', '1', '--offline'], cwd=base))
    # Libraries only: a test, bench, example or binary target is no crate code can name.
    libs = {'lib', 'rlib', 'dylib', 'cdylib', 'staticlib', 'proc-macro'}
    crates = {t['name'].replace('-', '_') for p in metadata['packages'] for t in p['targets']
              if libs & set(t['kind'])}
    crates |= {(d.get('rename') or d['name']).replace('-', '_')
               for p in metadata['packages'] for d in p['dependencies']}
    skip = base.parent / 'widen-skip.txt'
    skip.write_text(''.join(c + '\n' for c in sorted(crates)), encoding='utf-8')
    # The methods a patched copy may call: what the mods' code calls (`.name(`, `::name(`) or
    # names as a path's end, and what the patched functions' bodies call (horizon-pe-widen reads
    # them, TARGETS). One is made pub only where no trait declares a method of its name and its
    # type dereferences to no other: there no call that compiled can pick another after.
    hooks_now = base / 'native-hooks.json'
    if not hooks_now.is_file():
        fail('horizon-materialize wrote no native-hooks.json')
    slots = run([sys.executable, str(checkout / 'tools/older_mod_slots.py'), str(hooks_now), str(bundles)])
    targets = [l for l in slots.splitlines() if not l.startswith(('older_mod_slots', '  ')) and l.strip()]
    targets_file = base.parent / 'widen-targets.txt'
    targets_file.write_text(''.join(t + '\n' for t in targets), encoding='utf-8')
    called = set()
    for file in bundles.rglob('*.rs'):
        text = file.read_text(encoding='utf-8', errors='replace')
        called |= set(re.findall(r'\.\s*([a-z_][a-z0-9_]*)\s*(?:::\s*<|\()', text))
        called |= set(re.findall(r'::\s*([a-z_][a-z0-9_]*)\b', text))
    methods = base.parent / 'widen-methods.txt'
    methods.write_text(''.join(m + '\n' for m in sorted(called)), encoding='utf-8')
    # Every package's source (the game's crates and each dependency, as cargo metadata lists
    # them), the standard library's and the mods'.
    run(['rustup', 'component', 'add', 'rust-src'], cwd=base)
    sysroot = Path(run(['rustc', '--print', 'sysroot'], cwd=base).strip())
    library = sysroot / 'lib/rustlib/src/rust/library'
    if not library.is_dir():
        fail(f'no standard library source at {library}')
    sources = sorted({str(Path(p['manifest_path']).parent) for p in metadata['packages']})
    sources += [str(library), str(bundles)]
    others = base.parent / 'widen-sources.txt'
    others.write_text(''.join(s + '\n' for s in sources), encoding='utf-8')
    print(run([str(tools / 'horizon-pe-widen'), str(skip), str(methods), str(targets_file), str(others),
               str(base / 'crates/horizon-client/src'),
               str(base / 'crates/horizon-client-render/src'),
               # ViaHorizon's modules are in the protocol crate.
               str(base / 'crates/horizon-protocol/src')]).strip())
    lib = base / 'crates/horizon-client/src/lib.rs'
    lines = lib.read_text(encoding='utf-8').split('\n')
    if lines.count(FORBID) != 1:
        fail(f'{lib} no longer has: {FORBID}')
    lines.remove(FORBID)
    lib.write_text('\n'.join(lines), encoding='utf-8')
    out.mkdir(parents=True)
    hooks = base / 'native-hooks.json'
    if not hooks.is_file():
        fail('horizon-materialize wrote no native-hooks.json')
    shutil.move(str(hooks), out / 'native-hooks.json')
    (out / 'slots.txt').write_text(''.join(t + '\n' for t in targets), encoding='utf-8')
    print(f'{len(targets)} functions the mods patch')
    lower = mark_lower_targets(base, targets)
    print(len(lower), 'functions of lower crates marked replaceable:', ', '.join(lower)[:600])
    # The source the copies are taken from: the base as the staging pass will read it.
    shutil.copytree(base, out / 'source', symlinks=False)
    staged = run([str(tools / 'horizon-stage'), str(base), str(base / 'points.json'), str(base / 'internals.json'), commit],
                 cwd=base, env={**__import__('os').environ, 'HORIZON_PE_SLOTS': str(out / 'slots.txt')})
    for line in staged.splitlines():
        if line.startswith(('gave', 'staged ', 'exposed')):
            print(line[:240])
    print(f'older_mod_base: {base} is ready to build, at {commit}')


if __name__ == '__main__':
    main()
