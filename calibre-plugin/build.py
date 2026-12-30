#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Build target/kfxconv-calibre-<platform>.zip: the Calibre plugin with kfxconv inside.

    calibre-plugin/build.py                       # for this computer
    calibre-plugin/build.py --platform macos      # Intel and Apple silicon in one
    calibre-plugin/build.py --profile release     # the default is `fast`
    calibre-plugin/build.py --pack-all            # target/kfxconv-calibre.zip, for every platform

Each platform builds on its own system. `--pack-all` puts the programs those
builds left in target/programs/<platform>/ into one zip.
"""

import argparse
import hashlib
import os
import platform
import shutil
import subprocess
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLUGIN = ROOT / 'calibre-plugin'
PROGRAMS = ROOT / 'target' / 'programs'

# platform: (the name Calibre has for the system, the names rustc has for it)
PLATFORMS = {
    'linux-x64': ('linux', ['x86_64-unknown-linux-musl']),
    'linux-arm64': ('linux', ['aarch64-unknown-linux-musl']),
    'macos': ('osx', ['aarch64-apple-darwin', 'x86_64-apple-darwin']),
    'windows-x64': ('windows', ['x86_64-pc-windows-msvc']),
}
ANY_SYSTEM = "supported_platforms = ['linux', 'osx', 'windows']"


def this_platform():
    system, machine = platform.system(), platform.machine().lower()
    if system == 'Darwin':
        return 'macos'
    if system == 'Windows':
        return 'windows-x64'
    return 'linux-arm64' if machine in ('aarch64', 'arm64') else 'linux-x64'


def program_name(name):
    return 'kfxconv.exe' if name.startswith('windows') else 'kfxconv'


def compile_kfxconv(name, profile):
    """Compile kfxconv for one platform into target/programs/<platform>/."""
    targets = PLATFORMS[name][1]
    env = os.environ.copy()
    if any('windows' in t for t in targets):
        # No Visual C++ runtime to install.
        env['RUSTFLAGS'] = (env.get('RUSTFLAGS', '') + ' -C target-feature=+crt-static').strip()
    subprocess.run(['rustup', 'target', 'add', *targets], cwd=ROOT, check=True)
    programs = []
    for target in targets:
        subprocess.run(
            ['cargo', 'build', '--profile', profile, '--target', target, '-p', 'kfxconv', '--bin', 'kfxconv'],
            cwd=ROOT, env=env, check=True)
        programs.append(ROOT / 'target' / target / profile / program_name(name))
    out = PROGRAMS / name / program_name(name)
    out.parent.mkdir(parents=True, exist_ok=True)
    if len(programs) == 1:
        shutil.copy2(programs[0], out)
    else:
        subprocess.run(['lipo', '-create', '-output', out, *programs], check=True)
    return out


def pack(programs, out):
    """Write the plugin zip `out` with the program of each platform in `programs`."""
    init = (PLUGIN / '__init__.py').read_text(encoding='utf-8')
    if init.count(ANY_SYSTEM) != 1:
        raise SystemExit(f'__init__.py has to hold this line once: {ANY_SYSTEM}')
    systems = list(dict.fromkeys(PLATFORMS[name][0] for name in programs))
    init = init.replace(ANY_SYSTEM, f'supported_platforms = {systems!r}')
    with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as zf:
        zf.writestr('__init__.py', init)
        zf.write(PLUGIN / 'config.py', 'config.py')
        zf.writestr('plugin-import-name-kfxconv_output.txt', '')
        for name in ('LICENSE', 'NOTICE'):
            zf.write(ROOT / 'kfxconv' / name, name)
        for name, program in programs.items():
            data = program.read_bytes()
            zf.writestr(f'bundle/{name}/id', hashlib.sha256(data).hexdigest()[:16])
            zf.writestr(f'bundle/{name}/{program.name}', data)
    print(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--platform', choices=PLATFORMS, default=this_platform())
    parser.add_argument('--profile', default='fast')
    parser.add_argument('--pack-all', action='store_true',
                        help='compile nothing: pack the programs of every platform, already in target/programs/')
    args = parser.parse_args()

    if args.pack_all:
        programs = {name: PROGRAMS / name / program_name(name) for name in PLATFORMS}
        missing = [str(p) for p in programs.values() if not p.is_file()]
        if missing:
            raise SystemExit('missing: ' + ', '.join(missing))
        pack(programs, ROOT / 'target' / 'kfxconv-calibre.zip')
    else:
        program = compile_kfxconv(args.platform, args.profile)
        pack({args.platform: program}, ROOT / 'target' / f'kfxconv-calibre-{args.platform}.zip')


if __name__ == '__main__':
    main()
