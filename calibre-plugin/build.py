#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Build target/kfxconv-calibre-<platform>.zip: the Calibre plugin with kfxconv inside.

    calibre-plugin/build.py                       # for this computer
    calibre-plugin/build.py --platform macos      # Intel and Apple silicon in one
    calibre-plugin/build.py --profile release     # the default is `fast`

Each platform builds on its own system.
"""

import argparse
import hashlib
import os
import platform
import subprocess
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLUGIN = ROOT / 'calibre-plugin'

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


def compile_kfxconv(targets, profile, scratch):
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
        name = 'kfxconv.exe' if 'windows' in target else 'kfxconv'
        programs.append(ROOT / 'target' / target / profile / name)
    if len(programs) == 1:
        return programs[0]
    universal = Path(scratch) / 'kfxconv'
    subprocess.run(['lipo', '-create', '-output', universal, *programs], check=True)
    return universal


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--platform', choices=PLATFORMS, default=this_platform())
    parser.add_argument('--profile', default='fast')
    args = parser.parse_args()
    system, targets = PLATFORMS[args.platform]

    init = (PLUGIN / '__init__.py').read_text(encoding='utf-8')
    if init.count(ANY_SYSTEM) != 1:
        raise SystemExit(f'__init__.py has to hold this line once: {ANY_SYSTEM}')
    init = init.replace(ANY_SYSTEM, f'supported_platforms = [{system!r}]')

    out = ROOT / 'target' / f'kfxconv-calibre-{args.platform}.zip'
    with tempfile.TemporaryDirectory() as scratch:
        program = compile_kfxconv(targets, args.profile, scratch)
        data = program.read_bytes()
        with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as zf:
            zf.writestr('__init__.py', init)
            zf.write(PLUGIN / 'config.py', 'config.py')
            zf.writestr('plugin-import-name-kfxconv_output.txt', '')
            for name in ('LICENSE', 'NOTICE'):
                zf.write(ROOT / 'kfxconv' / name, name)
            zf.writestr('bundle-id', hashlib.sha256(data).hexdigest()[:16])
            zf.writestr(f'bundle/{program.name}', data)
    print(out)


if __name__ == '__main__':
    main()
