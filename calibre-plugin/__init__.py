# SPDX-License-Identifier: GPL-3.0-or-later
"""Calibre output plugin: writes KFX by handing Calibre's EPUB to kfxconv."""

import errno
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile

from calibre.customize.conversion import OptionRecommendation, OutputFormatPlugin
from calibre.ptempfile import TemporaryDirectory

# What the intermediate EPUB needs, whatever the user set for EPUB output.
EPUB_OPTIONS = {
    'epub_version': '3',
    'flow_size': 0,
    'dont_split_on_page_breaks': False,
    'no_svg_cover': True,
}


def this_platform():
    """This computer, by the name build.py has for it."""
    if os.name == 'nt':
        return 'windows-x64'
    if sys.platform == 'darwin':
        return 'macos'
    return 'linux-arm64' if platform.machine().lower() in ('aarch64', 'arm64') else 'linux-x64'


class KFXConvOutput(OutputFormatPlugin):
    name = 'KFXConv Output'
    author = 'Redv123'
    description = 'Convert books to KFX with kfxconv'
    version = (0, 1, 0)
    minimum_calibre_version = (6, 0, 0)
    # build.py narrows this to the systems of the programs it puts in.
    supported_platforms = ['linux', 'osx', 'windows']
    file_type = 'kfx'
    commit_name = 'kfxconv_output'

    options = {
        OptionRecommendation(
            name='kfx_grayscale', recommended_value=False,
            help='Turn color pictures black-and-white, for a smaller book on a grayscale Kindle.'),
        OptionRecommendation(
            name='kfx_image_size', recommended_value='1264x1680',
            help='Screen to scale larger pictures down to, in pixels, as WIDTHxHEIGHT: 1264x1680 for a Kindle '
                 'Paperwhite or Oasis, 1860x2480 for a Kindle Scribe. "original" keeps the original resolution. '
                 'The output profile in Page setup does not change this.'),
        OptionRecommendation(
            name='kfx_image_quality', recommended_value=85,
            help='Quality to compress the pictures at, 1 to 100. Lower makes a smaller book.'),
        OptionRecommendation(
            name='kfx_dictionaries', recommended_value=None,
            help='Folder of dictionaries for Japanese word segmentation: IPADIC in japanese/ipadic, '
                 'and any Kindle dictionaries beside it. Only Japanese books use it. When empty, '
                 'plugins/kfxconv/dictionaries in the calibre configuration folder is used, if there is one.'),
    }

    def bundled_kfxconv(self):
        """Path of this computer's kfxconv in the plugin's zip, unpacked on first use.

        `id` names the program's contents, so an updated plugin unpacks afresh.
        kfxconv looks for `dictionaries/` in the folders above itself, so
        `plugins/kfxconv/dictionaries/` serves every version.
        """
        from calibre.constants import config_dir

        root = os.path.join(config_dir, 'plugins', 'kfxconv')
        folder = f'bundle/{this_platform()}'
        name = 'kfxconv.exe' if os.name == 'nt' else 'kfxconv'
        with zipfile.ZipFile(self.plugin_path) as zf:
            if f'{folder}/id' not in zf.namelist():
                raise RuntimeError(f'{self.name}: this copy of the plugin has no kfxconv for {this_platform()}.')
            home = os.path.join(root, zf.read(f'{folder}/id').decode('ascii').strip())
            program = os.path.join(home, name)
            if os.path.isfile(program):
                return program
            os.makedirs(root, exist_ok=True)
            staging = tempfile.mkdtemp(dir=root)
            try:
                unpacked = os.path.join(staging, 'unpacked')
                os.mkdir(unpacked)
                with zf.open(f'{folder}/{name}') as src, open(os.path.join(unpacked, name), 'wb') as dst:
                    shutil.copyfileobj(src, dst)
                os.chmod(os.path.join(unpacked, name), 0o755)
                try:
                    os.rename(unpacked, home)
                except OSError:
                    # Another conversion job unpacked it first.
                    if not os.path.isfile(program):
                        raise
            finally:
                shutil.rmtree(staging, ignore_errors=True)
        return program

    def gui_configuration_widget(self, parent, get_option_by_name, get_option_help, db, book_id=None):
        from calibre_plugins.kfxconv_output.config import PluginWidget

        return PluginWidget(parent, get_option_by_name, get_option_help, db, book_id)

    # Preferences > Plugins > Customize plugin: the same page, saved as defaults.

    def customization_help(self, gui=False):
        return 'Set the defaults for KFX output in the calibre window.'

    def config_widget(self):
        options = {o.option.name: o for o in self.options}
        return self.gui_configuration_widget(None, options.get, lambda name: options[name].help, None)

    def save_settings(self, config_widget):
        config_widget.commit(save_defaults=True)

    def specialize_options(self, log, opts, input_fmt):
        # Comic input shrinks and grays its pages by default; kfxconv compresses
        # the pictures, so they reach it as they are.
        if hasattr(opts, 'no_process'):
            opts.no_process = True

    def convert(self, oeb_book, output, input_plugin, opts, log):
        from calibre.customize.ui import plugin_for_output_format

        kfxconv = self.bundled_kfxconv()
        epub_output = plugin_for_output_format('epub')
        for option in epub_output.options:
            name = option.option.name
            setattr(opts, name, EPUB_OPTIONS.get(name, option.recommended_value))

        with TemporaryDirectory('_kfxconv') as tdir:
            epub = os.path.join(tdir, 'book.epub')
            with epub_output:
                epub_output.convert(oeb_book, epub, input_plugin, opts, log)
            self.report_progress(0.5, 'Running kfxconv...')
            self.run_kfxconv(kfxconv, epub, os.path.abspath(output), opts, log)

    def run_kfxconv(self, kfxconv, epub, output, opts, log):
        cmd = [kfxconv, 'convert', epub, output, '--to', 'kfx']
        if opts.kfx_grayscale:
            cmd.append('--grayscale')
        if opts.kfx_image_size == 'original':
            cmd.append('--keep-images')
        else:
            cmd += ['--image-size', opts.kfx_image_size, '--image-quality', str(int(opts.kfx_image_quality))]
        env = os.environ.copy()
        if opts.kfx_dictionaries:
            folder = os.path.expanduser(opts.kfx_dictionaries)
            if not os.path.isdir(folder):
                raise ValueError(f'{self.name}: no dictionaries folder at {folder}')
            env['KFXCONV_JA_LOOKUP_DICT'] = folder
            ipadic = os.path.join(folder, 'japanese', 'ipadic')
            if os.path.isdir(ipadic):
                env['KFXCONV_IPADIC'] = ipadic
        log.info('Running:', ' '.join(cmd))
        flags = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
        try:
            process = subprocess.run(
                cmd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                creationflags=flags)
        except OSError as e:
            if e.errno == errno.ENOEXEC or getattr(e, 'winerror', None) in (193, 216):
                cpu = 'arm64' if platform.machine().lower() in ('arm64', 'aarch64') else 'x64'
                raise RuntimeError(
                    f'{self.name}: this copy of the plugin is for another kind of processor. '
                    f'Install the one for {platform.system()} {cpu}.') from e
            raise
        for line in process.stdout.decode('utf-8', 'replace').splitlines():
            log.info(line)
        if process.returncode != 0:
            raise RuntimeError(f'kfxconv failed with exit code {process.returncode}; its messages are in the log above')
