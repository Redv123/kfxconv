# SPDX-License-Identifier: GPL-3.0-or-later
"""Calibre output plugin: writes KFX by handing Calibre's EPUB,
or a fixed-layout book's own file, to kfxconv. It also registers
the plugins of read_kfx.py, which add and convert KFX books, and of
write_kfx.py, which puts changed metadata into them."""

import errno
import html
import os
import platform
import shutil
import subprocess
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

# Inputs that state a fixed layout and that kfxconv reads itself.
MOBI_FORMATS = ('azw3', 'azw', 'mobi', 'prc')
DIRECT_FORMATS = MOBI_FORMATS + ('epub', 'kepub')


# Calibre shows its messages as HTML.
DOWNLOAD = (
    '<li>Download <b>kfxconv-japanese-dictionary.zip</b> from '
    '<a href="https://github.com/Redv123/kfxconv/releases">the download page</a> and unzip it.</li>')
SET_UP_DICTIONARY = (
    f'<p>To set it up:</p><ol>{DOWNLOAD}'
    '<li>On the KFX output page, set <b>Japanese dictionaries folder</b> to the unzipped folder named '
    '<b>dictionaries</b>. The dictionary is in the <b>japanese</b> folder inside it.</li></ol>'
    '<p>If you have your own Kindle Japanese dictionary, put it in the <b>japanese</b> folder too.</p>')
ADD_IPADIC = (
    f'<p>To set it up:</p><ol>{DOWNLOAD}'
    '<li>Open the unzipped folder <b>dictionaries</b>, then <b>japanese</b>, and copy the <b>ipadic</b> folder in it '
    'next to your Kindle dictionary.</li></ol>')


def japanese_dictionaries(folder):
    """The folder of Japanese dictionaries `folder` is or holds, and the IPADIC in it or None.

    `folder` may be the one of every language, with a `japanese` folder in it,
    the Japanese one under any name, or IPADIC itself.
    """
    folder = os.path.abspath(os.path.expanduser(folder))
    if is_ipadic(folder):
        return os.path.dirname(folder), folder
    names = list_folder(folder)
    for name in names:
        if name.lower() == 'japanese' and os.path.isdir(os.path.join(folder, name)):
            folder = os.path.join(folder, name)
            names = list_folder(folder)
            break
    return folder, next((path for name in names if is_ipadic(path := os.path.join(folder, name))), None)


def list_folder(folder):
    try:
        return sorted(os.listdir(folder))
    except OSError:
        return []


def is_ipadic(folder):
    return all(os.path.isfile(os.path.join(folder, name)) for name in ('dict.trie', 'matrix.mtx'))


def is_kindle_dictionary(path):
    """Whether `path` is a Kindle dictionary for looking up Japanese words, by the language in its header."""
    if not path.lower().endswith(('.azw', '.azw3', '.mobi', '.prc')):
        return False
    try:
        with open(path, 'rb') as f:
            head = f.read(82)
            f.seek(int.from_bytes(head[78:82], 'big') + 96)
            language = f.read(4)
    except OSError:
        return False
    # A Windows language id, whose last byte is the language without its region; 0 in a book.
    return head[60:68] == b'BOOKMOBI' and language[3:] == b'\x11'


def lone_kindle_dictionary(folder):
    """The folder of a Kindle dictionary that has no IPADIC next to it to segment with, or None."""
    japanese, ipadic = japanese_dictionaries(folder)
    if not ipadic and any(is_kindle_dictionary(os.path.join(japanese, name)) for name in list_folder(japanese)):
        return japanese
    return None


def dictionary_problem(folder):
    """The title and text to show for a folder with no dictionary at all, or None."""
    if japanese_dictionaries(folder)[1] or lone_kindle_dictionary(folder):
        return None
    return 'Japanese dictionary not found', (
        f'<p>There is no Japanese dictionary in the folder you chose:<br><b>{html.escape(folder)}</b></p>'
        f'{SET_UP_DICTIONARY}<p>To convert without a dictionary, leave that setting empty.</p>')


def is_japanese(languages):
    return any(str(lang).lower().replace('_', '-').partition('-')[0] in ('ja', 'jpn') for lang in languages)


def same_picture(a, b):
    """Whether two covers show the same picture, whatever their size and compression."""
    from calibre.utils.img import image_from_data
    from qt.core import QImage, Qt

    def shades(data):
        img = image_from_data(data).scaled(
            16, 24, Qt.AspectRatioMode.IgnoreAspectRatio, Qt.TransformationMode.SmoothTransformation)
        img = img.convertToFormat(QImage.Format.Format_RGB32)
        colors = [img.pixelColor(x, y) for y in range(24) for x in range(16)]
        return [v for c in colors for v in (c.red(), c.green(), c.blue())]

    pairs = list(zip(shades(a), shades(b)))
    return sum(abs(x - y) for x, y in pairs) / len(pairs) < 8


def reading(sort, names, automatic):
    """The sort name `sort`, or None if it is one of `names` or what Calibre's `automatic` makes of one.

    Calibre fills in the sort name of a Japanese name with the name itself, which does not say how to read it.
    """
    return None if not sort or any(sort in (name, automatic(name)) for name in names if name) else sort


def bundled_kfxconv(plugin_path):
    """Path of the kfxconv in the plugin's zip, unpacked on first use.

    Its folder is named by the program's checksum, so an updated plugin
    unpacks afresh. kfxconv looks for `dictionaries/` in the folders above
    itself, so `plugins/kfxconv/dictionaries/` serves every version.
    """
    from calibre.constants import config_dir

    root = os.path.join(config_dir, 'plugins', 'kfxconv')
    name = 'kfxconv.exe' if os.name == 'nt' else 'kfxconv'
    with zipfile.ZipFile(plugin_path) as zf:
        info = zf.getinfo(name)
        home = os.path.join(root, f'{info.CRC:08x}-{info.file_size}')
        program = os.path.join(home, name)
        if os.path.isfile(program):
            return program
        os.makedirs(root, exist_ok=True)
        staging = tempfile.mkdtemp(dir=root)
        try:
            unpacked = os.path.join(staging, 'unpacked')
            os.mkdir(unpacked)
            os.chmod(zf.extract(info, unpacked), 0o755)
            try:
                os.rename(unpacked, home)
            except OSError:
                # Another conversion job unpacked it first.
                if not os.path.isfile(program):
                    raise
        finally:
            shutil.rmtree(staging, ignore_errors=True)
    return program


def run_program(cmd, log, env=None):
    """Run kfxconv with its messages in the log. Returns its exit code and the lines it wrote."""
    log.info('Running:', ' '.join(cmd))
    try:
        process = subprocess.run(
            cmd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    except OSError as e:
        if e.errno == errno.ENOEXEC or getattr(e, 'winerror', None) in (193, 216):
            cpu = 'arm64' if platform.machine().lower() in ('arm64', 'aarch64') else 'x64'
            raise RuntimeError(
                'kfxconv: this copy of the plugin is for another kind of processor. '
                f'Install the one for {platform.system()} {cpu}.') from e
        raise
    lines = process.stdout.decode('utf-8', 'replace').splitlines()
    for line in lines:
        log.info(line)
    return process.returncode, lines


class KFXConvOutput(OutputFormatPlugin):
    name = 'KFXConv Output'
    author = 'Redv123'
    description = 'Convert books to KFX with kfxconv'
    version = (0, 0, 0)  # build.py puts the version of kfxconv here.
    minimum_calibre_version = (6, 0, 0)
    # build.py narrows this to the system of the kfxconv it puts in.
    supported_platforms = ['linux', 'osx', 'windows']
    file_type = 'kfx'
    commit_name = 'kfxconv_output'

    options = {
        OptionRecommendation(
            name='kfx_reflow_fixed_layout', recommended_value=False,
            help='Convert a manga or other fixed-layout AZW3, MOBI or EPUB as an ordinary reflowable book. '
                 'It then loses its facing pages and panel zoom, but settings such as Look & feel and '
                 'Search & replace apply to it. By default the original file is converted directly, which keeps '
                 'the layout, and only the title, authors, publisher, comments and cover set in calibre apply.'),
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
                 'and any Kindle dictionaries in japanese. Only Japanese books use it.'),
    }

    def initialize(self):
        """Let Calibre add and convert KFX books and change their metadata, unless jhowell's plugins do.

        KFX Input supports more kinds of books, and KFX Output has a metadata writer.
        Calibre loads one plugin from a zip, so this one registers the others.
        """
        from calibre.customize import PluginInstallationType, ui

        def is_enabled(name):
            return name in ui.config['plugins'] and not ui.is_disabled(name)

        def register(kind):
            plugin = kind(self.plugin_path)
            # It comes and goes with this plugin, and has no Remove button of its own.
            plugin.installation_type = PluginInstallationType.BUILTIN
            plugin.initialize()
            ui._initialized_plugins.append(plugin)

        if not is_enabled('KFX Output'):
            from calibre_plugins.kfxconv_output.write_kfx import KFXConvMetadataWriter

            register(KFXConvMetadataWriter)
        if is_enabled('KFX Input'):
            return
        from calibre_plugins.kfxconv_output.read_kfx import KFXConvGather, KFXConvInput, KFXConvMetadataReader

        for kind in (KFXConvInput, KFXConvMetadataReader, KFXConvGather):
            register(kind)
        # Calibre refuses to add the KFX books of a Kindle that connects as a USB drive.
        from calibre.devices.kindle.driver import KINDLE

        KINDLE.VIRTUAL_BOOK_EXTENSIONS = KINDLE.VIRTUAL_BOOK_EXTENSIONS - {'kfx'}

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
        self.source = None
        self.expects_source = not opts.kfx_reflow_fixed_layout and input_fmt.lower() in DIRECT_FORMATS
        if self.expects_source:
            self.note_source(input_fmt)

    def note_source(self, input_fmt):
        """Have the input plugin leave the path of the book it reads in `self.source`.

        Calibre gives an output plugin only the book it made of the file. It
        calls specialize_options just before the input plugin's convert.
        """
        from calibre.customize.ui import plugin_for_input_format

        input_plugin = plugin_for_input_format(input_fmt)
        convert = input_plugin.convert

        def noting_convert(stream, *args, **kwargs):
            del input_plugin.convert  # the class's own again
            self.source = getattr(stream, 'name', None)
            return convert(stream, *args, **kwargs)

        input_plugin.convert = noting_convert

    def convert(self, oeb_book, output, input_plugin, opts, log):
        from calibre.customize.ui import plugin_for_output_format

        self.check_dictionaries(oeb_book, opts)
        self.keep_readings(oeb_book)
        kfxconv = bundled_kfxconv(self.plugin_path)
        if not opts.kfx_reflow_fixed_layout and self.convert_fixed_layout(kfxconv, oeb_book, output, opts, log):
            return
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

    def keep_readings(self, oeb_book):
        """Sort a book that was a KFX by the readings it had, unless a sort name was set in Calibre."""
        from calibre.ebooks.metadata import author_to_author_sort, title_sort

        old = getattr(oeb_book, 'kfx_metadata', None)
        if not old:
            return
        metadata = oeb_book.metadata
        if metadata.title:
            title = str(metadata.title[0])
            sort = str(metadata.title_sort[0]) if metadata.title_sort else None
            if not reading(sort, (title, old['title']), title_sort):
                own = old.get('title_sort') if title == old['title'] else None
                metadata.clear('title_sort')
                metadata.add('title_sort', own or title_sort(title))
        readings = {c['name']: c.get('file_as') for c in old.get('creators', [])}
        authors = [c for c in metadata.creator if c.role.lower() in ('aut', '')]
        for i, author in enumerate(authors):
            # Calibre gives every author the sort names of them all.
            sorts = (author.file_as or '').split(' & ')
            sort = sorts[i] if len(sorts) == len(authors) else None
            name = str(author)
            author.file_as = (
                reading(sort, (name, *readings), author_to_author_sort)
                or readings.get(name) or author_to_author_sort(name))

    def check_dictionaries(self, oeb_book, opts):
        """Stop a Japanese book whose dictionaries folder has no dictionary, and tell the user how to set it up."""
        if not opts.kfx_dictionaries or not is_japanese(oeb_book.metadata.language):
            return
        problem = dictionary_problem(opts.kfx_dictionaries)
        if problem:
            from calibre.ebooks.conversion import ConversionUserFeedBack

            raise ConversionUserFeedBack(*problem, level='error')

    def convert_fixed_layout(self, kfxconv, oeb_book, output, opts, log):
        """Convert a fixed-layout book from its own file. False leaves the book to the EPUB route."""
        source = self.source
        if not source or not os.path.isfile(source):
            if self.expects_source:
                log.warning('Calibre did not say which file it read: a fixed layout would be lost')
            return False
        if not self.is_fixed_layout(kfxconv, source):
            return False
        log.info('Fixed-layout book: converting the original file, without the changes other pages of the dialog make')
        self.report_progress(0.5, 'Running kfxconv...')
        with TemporaryDirectory('_kfxconv') as tdir:
            try:
                source = self.with_metadata(source, tdir, oeb_book, opts, log)
            except Exception:
                log.exception('Could not put the metadata set in calibre into the book; its own is kept')
            self.run_kfxconv(kfxconv, source, os.path.abspath(output), opts, log)
        if self.is_fixed_layout(kfxconv, output):
            return True
        log.warning('Not every page of this book is a single picture, so it cannot keep its fixed layout: '
                    'converting it as a reflowable book')
        return False

    def is_fixed_layout(self, kfxconv, book):
        process = subprocess.run(
            [kfxconv, 'info', book], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        head = process.stdout.decode('utf-8', 'replace').partition('\nSpine (')[0]
        return '\nFixed layout: yes' in head

    def with_metadata(self, source, folder, oeb_book, opts, log):
        """`source`, or a copy in `folder` with the metadata and cover set in calibre where they differ."""
        from calibre.ebooks.metadata.book.base import Metadata
        from calibre.ebooks.metadata.meta import get_metadata

        ext = os.path.splitext(source)[1][1:].lower()
        kind = 'mobi' if ext in MOBI_FORMATS else 'epub'
        with open(source, 'rb') as f:
            old = get_metadata(f, kind)

        wanted = oeb_book.metadata
        title = str(wanted.title[0]) if wanted.title else old.title
        authors = [str(c) for c in wanted.creator if c.role.lower() in ('aut', '')] or old.authors
        publisher = str(wanted.publisher[0]) if wanted.publisher else None
        comments = str(wanted.description[0]) if wanted.description else None
        new = Metadata(title, authors)
        changed = []
        if title != old.title:
            changed.append('title')
        if authors != old.authors:
            changed.append('authors')
        if publisher and publisher != old.publisher:
            new.publisher = publisher
            changed.append('publisher')
        if comments and comments != old.comments:
            new.comments = comments
            changed.append('comments')
        if opts.cover and not opts.prefer_metadata_cover and os.path.isfile(opts.cover):
            with open(opts.cover, 'rb') as f:
                cover = f.read()
            old_cover = old.cover_data[1] if old.cover_data else None
            if not old_cover or not same_picture(cover, old_cover):
                new.cover_data = ('jpg', cover)
                changed.append('cover')
        if not changed:
            return source

        log.info('Set in calibre:', ', '.join(changed))
        copy = os.path.join(folder, f'book.{ext}')
        shutil.copyfile(source, copy)
        with open(copy, 'r+b') as f:
            if kind == 'mobi':
                self.set_mobi_metadata(f, new, changed)
            else:
                from calibre.ebooks.metadata.epub import set_metadata

                if 'authors' not in changed:
                    new.authors = []
                if 'title' not in changed:
                    new.title = None
                set_metadata(f, new)
        return copy

    def set_mobi_metadata(self, stream, new, changed):
        from calibre.ebooks.metadata.mobi import MetadataUpdater

        updater = MetadataUpdater(stream)
        # The katakana readings Kindle sorts by belong to the old names. Of
        # several authors' readings the updater keeps one, so none is kept.
        if 'title' in changed:
            updater.original_exth_records.pop(508, None)
        if 'authors' in changed or len(new.authors) > 1:
            updater.original_exth_records.pop(517, None)
        updater.update(new)

    def run_kfxconv(self, kfxconv, book, output, opts, log):
        cmd = [kfxconv, 'convert', book, output, '--to', 'kfx']
        if opts.kfx_grayscale:
            cmd.append('--grayscale')
        if opts.kfx_image_size == 'original':
            cmd.append('--keep-images')
        else:
            cmd += ['--image-size', opts.kfx_image_size, '--image-quality', str(int(opts.kfx_image_quality))]
        env = os.environ.copy()
        if opts.kfx_dictionaries:
            japanese, ipadic = japanese_dictionaries(opts.kfx_dictionaries)
            if ipadic:
                env['KFXCONV_JA_LOOKUP_DICT'] = japanese
                env['KFXCONV_IPADIC'] = ipadic
            else:
                log.warning(f'No IPADIC in {japanese}')
        if run_program(cmd, log, env)[0] != 0:
            raise RuntimeError('kfxconv failed; its messages are in the log above')
