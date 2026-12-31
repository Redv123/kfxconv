# SPDX-License-Identifier: GPL-3.0-or-later
"""Adds KFX books to Calibre and converts them: kfxconv makes an EPUB of the book, and Calibre's EPUB input reads that."""

import html
import json
import lzma
import os
import re
import shutil
import subprocess
import zipfile

from calibre.customize import FileTypePlugin, MetadataReaderPlugin
from calibre.ebooks import BOOK_EXTENSIONS, DRMError
from calibre.ebooks.conversion.plugins.epub_input import EPUBInput
from calibre.ptempfile import TemporaryDirectory
from calibre_plugins.kfxconv_output import KFXConvOutput, bundled_kfxconv, run_program

FILE_TYPES = {'kfx', 'kfx-zip'}
KFX = b'CONT'
PROTECTED = b'\xeaDRMION\xee'

for ext in FILE_TYPES:
    if ext not in BOOK_EXTENSIONS:
        BOOK_EXTENSIONS.append(ext)  # for the Add books dialog


def file_of(stream, folder, ext):
    """The path of the book in `stream`, which is copied to `folder` if it is no file."""
    path = getattr(stream, 'name', None)
    if isinstance(path, str) and os.path.isfile(path):
        return os.path.abspath(path)
    # For its list of the books on a Kindle, Calibre passes the bytes of a metadata.kfx under that name.
    path = os.path.join(folder, 'metadata.kfx' if path == 'metadata.kfx' else f'book.{ext}')
    stream.seek(0)
    with open(path, 'wb') as f:
        shutil.copyfileobj(stream, f)
    return path


def containers(path, original=None):
    """The (name, start, read) of each file that makes up the book, `read` giving the whole of it.

    A bundle holds them all. A Kindle keeps those beside the main one in a .sdr folder, which is
    looked for at `original` if `path` is a copy.
    """
    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as zf:
            for info in zf.infolist():
                with zf.open(info) as f:
                    start = f.read(8)
                yield info.filename, start, lambda info=info: zipfile.ZipFile(path).read(info)
        return
    files = [path]
    for folder, _, names in os.walk(os.path.splitext(original or path)[0] + '.sdr'):
        files += [os.path.join(folder, name) for name in names if name.lower().endswith('.kfx')]
    for file in files:
        with open(file, 'rb') as f:
            start = f.read(8)
            yield file, start, lambda file=file: open_bytes(file)


def open_bytes(path):
    with open(path, 'rb') as f:
        return f.read()


def is_protected(path):
    return any(start == PROTECTED for _, start, _ in containers(path))


def unpack_metadata(data):
    """The KFX in the metadata.kfx of a protected book, which is compressed but not encrypted, or None."""
    unpacked, at = b'', 0
    while (at := data.find(b'\x5d\x00\x00', at)) >= 0:
        decompressor = lzma.LZMADecompressor(format=lzma.FORMAT_ALONE)
        try:
            part = decompressor.decompress(data[at:])
        except lzma.LZMAError:
            part = b''
        if part and decompressor.eof:
            unpacked += part
            at = len(data) - len(decompressor.unused_data)
        else:
            at += 1
    return unpacked if unpacked.startswith(KFX) else None


def open_parts(path, folder):
    """A bundle, in `folder`, of the parts of a protected book that are not encrypted: its metadata and pictures."""
    bundle = os.path.join(folder, 'open.kfx-zip')
    found = False
    with zipfile.ZipFile(bundle, 'w') as zf:
        for i, (name, start, read) in enumerate(containers(path)):
            data = None
            if start.startswith(KFX):
                data = read()
            elif start == PROTECTED and os.path.basename(name).lower() == 'metadata.kfx':
                data = unpack_metadata(read())
                found = found or data is not None
            if data:
                zf.writestr(f'{i}.kfx', data)
    if not found:
        raise DRMError('This book has DRM, and its title and cover cannot be read')
    return bundle


def read_info(kfxconv, path, cover=None):
    """The metadata kfxconv finds in the book. Its cover goes to the file `cover`, if one is named."""
    process = subprocess.run(
        [kfxconv, 'info', '--json', '--metadata-only', *(['--cover', cover] if cover else []), path],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    if process.returncode != 0:
        raise ValueError(process.stderr.decode('utf-8', 'replace').strip())
    return json.loads(process.stdout.decode('utf-8'))['metadata']


class KFXConvInput(EPUBInput):
    name = 'KFXConv Input'
    author = KFXConvOutput.author
    description = 'Convert KFX books with kfxconv'
    version = KFXConvOutput.version
    minimum_calibre_version = KFXConvOutput.minimum_calibre_version
    supported_platforms = KFXConvOutput.supported_platforms
    file_types = FILE_TYPES
    commit_name = 'kfxconv_input'
    # Calibre converts with the first plugin for a format, even a disabled one: come before KFX Input's 1.
    priority = 2

    def gui_configuration_widget(self, *args, **kwargs):
        return None

    def convert(self, stream, options, file_ext, log, accelerators):
        from calibre.ebooks.conversion import ConversionUserFeedBack

        with TemporaryDirectory('_kfxconv') as tdir:
            book = file_of(stream, tdir, file_ext)
            if is_protected(book):
                raise DRMError('This book has DRM')
            kfxconv = bundled_kfxconv(self.plugin_path)
            epub = os.path.join(tdir, 'book.epub')
            code, lines = run_program(
                [kfxconv, 'convert', book, epub, '--from', 'kfx', '--no-validate'], log)
            if code != 0:
                reason = next((line[7:] for line in lines if line.startswith('error: ')), 'see the log')
                raise ConversionUserFeedBack(
                    'Cannot convert this KFX', f'<p>{html.escape(reason)}</p>', level='error')
            self.metadata = read_info(kfxconv, book)
            if self.metadata.get('fixed_layout'):
                log.warning('This is a manga or other fixed-layout book, and calibre does not keep such a layout. '
                            'To keep it, run on the command line: kfxconv convert book.kfx book.epub')
            with open(epub, 'rb') as f:
                return super().convert(f, options, 'epub', log, accelerators)

    def postprocess_book(self, oeb, opts, log):
        super().postprocess_book(oeb, opts, log)
        oeb.kfx_metadata = self.metadata  # for KFXConvOutput.keep_readings


class KFXConvMetadataReader(MetadataReaderPlugin):
    name = 'KFXConv metadata reader'
    author = KFXConvOutput.author
    description = 'Read the title, authors and cover of KFX books with kfxconv'
    version = KFXConvOutput.version
    minimum_calibre_version = KFXConvOutput.minimum_calibre_version
    supported_platforms = KFXConvOutput.supported_platforms
    file_types = FILE_TYPES

    def get_metadata(self, stream, ftype):
        from calibre.ebooks.metadata.book.base import Metadata
        from calibre.utils.date import parse_only_date
        from calibre.utils.localization import canonicalize_lang

        with TemporaryDirectory('_kfxconv') as tdir:
            book = file_of(stream, tdir, ftype)
            if is_protected(book):
                book = open_parts(book, tdir)
            cover = os.path.join(tdir, 'cover')
            info = read_info(bundled_kfxconv(self.plugin_path), book, cover)

            creators = info.get('creators', [])
            authors = [c['name'] for c in creators if 'aut' in c.get('roles', ['aut'])] or [c['name'] for c in creators]
            mi = Metadata(info['title'] or 'Unknown', authors or ['Unknown'])
            if os.path.isfile(cover):
                picture = open_bytes(cover)
                mi.cover_data = ('png' if picture.startswith(b'\x89PNG') else 'jpeg', picture)
        language = canonicalize_lang(info.get('language'))
        if language:
            mi.languages = [language]
        if info.get('publisher'):
            mi.publisher = info['publisher']
        if info.get('description'):
            mi.comments = info['description']
        if info.get('subjects'):
            mi.tags = info['subjects']
        if info.get('date'):
            try:
                mi.pubdate = parse_only_date(info['date'], assume_utc=True)
            except Exception:
                pass  # no date
        # A book kfxconv made has an id of 32 characters here, which is not Amazon's.
        if re.fullmatch('[0-9A-Z]{10}', info.get('asin') or ''):
            mi.set_identifiers({'mobi-asin': info['asin']})
        return mi


class KFXConvGather(FileTypePlugin):
    name = 'KFXConv import'
    author = KFXConvOutput.author
    description = 'Put a KFX that a Kindle keeps in several files into one when it is added to the library'
    version = KFXConvOutput.version
    minimum_calibre_version = KFXConvOutput.minimum_calibre_version
    supported_platforms = KFXConvOutput.supported_platforms
    file_types = {'kfx'}
    on_import = True

    def run(self, path):
        from calibre.utils.logging import Log

        parts = list(containers(path, self.original_path_to_file))
        # Without the key a protected book stays as it is.
        if len(parts) < 2 or any(start == PROTECTED for _, start, _ in parts):
            return path
        with TemporaryDirectory('_kfxconv') as tdir:
            bundle = os.path.join(tdir, 'book.kfx-zip')
            with zipfile.ZipFile(bundle, 'w') as zf:
                for i, (_, _, read) in enumerate(parts):
                    zf.writestr(f'{i}.kfx', read())
            whole = self.temporary_file('.kfx').name
            code, _ = run_program([bundled_kfxconv(self.plugin_path), 'convert', bundle, whole], Log())
        return whole if code == 0 else path
