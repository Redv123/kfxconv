#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Build target/kfxconv-<version>-<platform>.zip: kfxconv and its Calibre plugin in one.

    calibre-plugin/build.py                       # for this computer
    calibre-plugin/build.py --platform macos      # Intel and Apple silicon in one
    calibre-plugin/build.py --profile release     # the default is `fast`

Calibre loads the zip as it is, and unzipped it holds the command line program.
Each platform builds on its own system.
"""

import argparse
import os
import platform
import re
import subprocess
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLUGIN = ROOT / 'calibre-plugin'

# platform: (the name Calibre has for the system, the names rustc has for it)
PLATFORMS = {
    'linux-x64': ('linux', ['x86_64-unknown-linux-musl']),
    'linux-arm64': ('linux', ['aarch64-unknown-linux-musl']),
    'macos': ('osx', ['aarch64-apple-darwin', 'x86_64-apple-darwin']),
    'windows': ('windows', ['x86_64-pc-windows-msvc']),
}
ANY_SYSTEM = "supported_platforms = ['linux', 'osx', 'windows']"
ANY_VERSION = 'version = (0, 0, 0)'


def this_platform():
    system, machine = platform.system(), platform.machine().lower()
    if system == 'Darwin':
        return 'macos'
    if system == 'Windows':
        return 'windows'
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
    for line in (ANY_SYSTEM, ANY_VERSION):
        if init.count(line) != 1:
            raise SystemExit(f'__init__.py has to hold this line once: {line}')
    init = init.replace(ANY_SYSTEM, f'supported_platforms = [{system!r}]')
    manifest = (ROOT / 'kfxconv' / 'Cargo.toml').read_text(encoding='utf-8')
    version = re.search(r'^version = "(.+)"', manifest, re.M).group(1)
    init = init.replace(ANY_VERSION, f'version = {tuple(map(int, version.split(".")))}')

    out = ROOT / 'target' / f'kfxconv-{version}-{args.platform}.zip'
    with tempfile.TemporaryDirectory() as scratch:
        program = compile_kfxconv(targets, args.profile, scratch)
        # unzip reads the executable bit from here, on a zip made on Windows too.
        entry = zipfile.ZipInfo(program.name, time.localtime()[:6])
        entry.create_system = 3
        entry.external_attr = 0o100755 << 16
        with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as zf:
            zf.writestr(entry, program.read_bytes(), zipfile.ZIP_DEFLATED)
            zf.writestr('__init__.py', init)
            for name in ('config.py', 'read_kfx.py', 'write_kfx.py'):
                zf.write(PLUGIN / name, name)
            zf.writestr('plugin-import-name-kfxconv_output.txt', '')
            for name in ('LICENSE', 'NOTICE'):
                zf.write(ROOT / 'kfxconv' / name, name)
    print(out)


if __name__ == '__main__':
    main()
