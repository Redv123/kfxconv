# SPDX-License-Identifier: GPL-3.0-or-later
"""Puts the metadata and cover set in Calibre into KFX books. Calibre asks for it with a copy of
the book when it sends one to a Kindle or saves it to disk, and with the book itself for Embed metadata."""

import html
import json
import os
import re
import shutil

from calibre.customize import MetadataWriterPlugin
from calibre.ptempfile import TemporaryDirectory
from calibre.utils.logging import default_log
from calibre_plugins.kfxconv_output import KFXConvOutput, bundled_kfxconv, reading, run_program, same_picture
from calibre_plugins.kfxconv_output.read_kfx import is_protected, open_bytes, read_info


def plain_text(comments):
    """Calibre's comments without their HTML, a paragraph to a line: a KFX description is plain text."""
    if not re.search(r'</?[a-zA-Z][^>]*>', comments):
        return comments
    text = re.sub(r'\s+', ' ', comments)
    text = re.sub(r'(?i)<br\b[^>]*>|</(p|div|li|h[1-6]|blockquote|tr)\s*>', '\n', text)
    text = html.unescape(re.sub(r'<[^>]+>', '', text))
    return '\n'.join(line.strip() for line in text.split('\n') if line.strip())


def new_metadata(mi, old, remove_empty):
    """What differs in `mi` from `old`, the metadata in the book, in the form `kfxconv kfx set-metadata` reads.

    `remove_empty` takes out of the book what is empty in Calibre.
    """
    from calibre.ebooks.metadata import author_to_author_sort, title_sort
    from calibre.utils.date import as_local_time, as_utc, is_date_undefined, parse_only_date

    new = {}
    if not mi.is_null('title'):
        languages = (None, *mi.languages[:1])
        names = [title_sort(t, lang=lang) for t in (mi.title, old['title']) for lang in languages]
        sort = reading(mi.title_sort, (mi.title, old['title'], *names), title_sort)
        if mi.title != old['title'] or (sort and sort != old.get('title_sort')):
            new['title'] = mi.title
            if sort:
                new['title_sort'] = sort

    if not mi.is_null('authors'):
        old_creators = [(c['name'], c.get('file_as')) for c in old.get('creators', [])]
        readings = dict(old_creators)
        sorts = (mi.author_sort or '').split(' & ')
        if len(sorts) != len(mi.authors):
            sorts = [None] * len(mi.authors)
        creators = []
        for name, sort in zip(mi.authors, sorts):
            sort = reading(sort, (name, *readings), author_to_author_sort)
            creators.append((name, sort or readings.get(name)))
        if creators != old_creators:
            new['creators'] = [{'name': name, 'file_as': sort} for name, sort in creators]

    for key, value in (('publisher', mi.publisher), ('description', plain_text(mi.comments or ''))):
        if (value or remove_empty) and (value or '') != old.get(key, ''):
            new[key] = value or ''

    if not is_date_undefined(mi.pubdate):
        def day(date):
            # A date read from a book is midnight in UTC, one picked in Calibre is in local time.
            date = as_utc(date)
            return (as_local_time(date) if date.hour or date.minute else date).date()

        try:
            same = day(parse_only_date(old['date'], assume_utc=True)) == day(mi.pubdate)
        except Exception:
            same = False  # no date in the book
        if not same:
            new['date'] = day(mi.pubdate).isoformat()
    return new


class KFXConvMetadataWriter(MetadataWriterPlugin):
    name = 'KFXConv metadata writer'
    author = KFXConvOutput.author
    description = 'Put the title, authors, comments and cover set in calibre into KFX books, such as those sent to a Kindle'
    version = KFXConvOutput.version
    minimum_calibre_version = KFXConvOutput.minimum_calibre_version
    supported_platforms = KFXConvOutput.supported_platforms
    file_types = {'kfx'}

    def set_metadata(self, stream, mi, ftype):
        with TemporaryDirectory('_kfxconv') as tdir:
            book, cover, new_cover, new_json = (
                os.path.join(tdir, name) for name in ('book.kfx', 'cover', 'new_cover', 'new.json'))
            stream.seek(0)
            with open(book, 'wb') as f:
                shutil.copyfileobj(stream, f)
            if is_protected(book):
                return  # Without the key it stays as it is.
            kfxconv = bundled_kfxconv(self.plugin_path)
            new = new_metadata(mi, read_info(kfxconv, book, cover), self.apply_null)

            cmd = [kfxconv, 'kfx', 'set-metadata', book, book]
            picture = mi.cover_data[1] if mi.cover_data else None
            if not picture and mi.cover and os.path.isfile(mi.cover):
                picture = open_bytes(mi.cover)
            if picture and not (os.path.isfile(cover) and same_picture(picture, open_bytes(cover))):
                with open(new_cover, 'wb') as f:
                    f.write(picture)
                cmd += ['--cover', new_cover]
            if new:
                with open(new_json, 'w', encoding='utf-8') as f:
                    json.dump(new, f)
                cmd += ['--json', new_json]
            if len(cmd) == 5:
                return  # The book has it all.
            code, lines = run_program(cmd, default_log)
            if code != 0:
                raise ValueError('\n'.join(lines))
            changed = open_bytes(book)
        stream.seek(0)
        stream.truncate()
        stream.write(changed)
        stream.seek(0)
