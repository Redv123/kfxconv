# SPDX-License-Identifier: GPL-3.0-or-later
"""The KFX output page of Calibre's conversion dialog."""

import html

from calibre.gui2 import choose_dir, error_dialog, gprefs
from calibre.gui2.convert import Widget
from calibre.gui2.dialogs.message_box import MessageBox
from calibre_plugins.kfxconv_output import (
    ADD_IPADIC, SET_UP_DICTIONARY, dictionary_problem, is_japanese, lone_kindle_dictionary)
from qt.core import QCheckBox, QComboBox, QFormLayout, QHBoxLayout, QLabel, QLineEdit, QPushButton, QSpinBox, QWidget

# Calibre's list of questions not to ask again, which its preferences can clear, and the names of ours in it.
SKIPPED_QUESTIONS = 'questions_to_auto_skip'
CONVERT_WITHOUT_DICTIONARY = 'kfxconv_convert_without_japanese_dictionary'
CONVERT_WITHOUT_IPADIC = 'kfxconv_convert_without_ipadic'
NO_WORDS = 'You can still convert the book, but selecting text on the Kindle will not pick out whole words to look up.'
CUSTOM = 'custom'
ORIGINAL = 'original'
SIZES = (
    ('Kindle Paperwhite / Oasis (1264 × 1680)', '1264x1680'),
    ('Kindle Scribe (1860 × 2480)', '1860x2480'),
    ('Custom size', CUSTOM),
    ('Keep original resolution', ORIGINAL),
)
# Shown when the mouse is over the checkbox: the option's own help is about turning it off.
KEEP_FIXED_LAYOUT_HELP = (
    'Keep the pages of a manga as the publisher laid them out, with facing pages side by side in landscape and panel '
    'zoom. The usual conversion in calibre loses these, so the original file is converted directly instead. '
    'The title, authors, publisher, comments and cover you set here still apply, but settings such as Look & feel and '
    'Search & replace do not. Books without a fixed layout are converted as usual.')


class PluginWidget(Widget):
    TITLE = 'KFX output'
    HELP = 'Options specific to KFX output'
    COMMIT_NAME = 'kfxconv_output'
    ICON = 'mimetypes/kfx.png'

    def __init__(self, parent, get_option, get_help, db=None, book_id=None):
        Widget.__init__(self, parent, [
            'kfx_reflow_fixed_layout', 'kfx_image_size', 'kfx_image_quality', 'kfx_grayscale', 'kfx_dictionaries'])
        self.db, self.book_id = db, book_id
        self.initialize_options(get_option, get_help, db, book_id)

    def setupUi(self, _):
        form = QFormLayout(self)
        # Ticked keeps the layout: the opposite of the option, which is off by default as calibre's switches are.
        self.opt_kfx_reflow_fixed_layout = QCheckBox('&Keep the fixed layout of manga (AZW3, MOBI, EPUB)', self)
        form.addRow(self.opt_kfx_reflow_fixed_layout)
        self.opt_kfx_image_size = QComboBox(self)
        for label, size in SIZES:
            self.opt_kfx_image_size.addItem(label, size)
        form.addRow(self.label('&Fit pictures to:', self.opt_kfx_image_size), self.opt_kfx_image_size)

        self.custom = QWidget(self)
        row = QHBoxLayout(self.custom)
        row.setContentsMargins(0, 0, 0, 0)
        self.custom_width, self.custom_height = QSpinBox(self), QSpinBox(self)
        for spin, value in ((self.custom_width, 1264), (self.custom_height, 1680)):
            spin.setRange(100, 10000)
            spin.setSuffix(' px')
            spin.setValue(value)
            spin.valueChanged.connect(self.changed_signal)
        row.addWidget(self.custom_width)
        row.addWidget(QLabel('×', self))
        row.addWidget(self.custom_height)
        row.addStretch()
        form.addRow('', self.custom)

        self.opt_kfx_image_quality = QSpinBox(self)
        self.opt_kfx_image_quality.setRange(1, 100)
        form.addRow(self.label('Picture &quality:', self.opt_kfx_image_quality), self.opt_kfx_image_quality)
        self.opt_kfx_grayscale = QCheckBox('Turn pictures &black-and-white', self)
        form.addRow(self.opt_kfx_grayscale)

        self.opt_kfx_dictionaries = QLineEdit(self)
        self.opt_kfx_dictionaries.setPlaceholderText('Optional')
        browse = QPushButton('B&rowse…', self)
        browse.clicked.connect(self.browse)
        row = QHBoxLayout()
        row.addWidget(self.opt_kfx_dictionaries)
        row.addWidget(browse)
        form.addRow(self.label('Japanese &dictionaries folder:', self.opt_kfx_dictionaries), row)

        self.opt_kfx_image_size.currentIndexChanged.connect(self.size_changed)
        self.size_changed()

    def label(self, text, buddy):
        # Calibre shows an option's help for labels made in Python only, not
        # for those QFormLayout makes from a string.
        label = QLabel(text, self)
        label.setBuddy(buddy)
        return label

    def setup_help(self, get_help):
        Widget.setup_help(self, get_help)
        self.opt_kfx_reflow_fixed_layout._help = KEEP_FIXED_LAYOUT_HELP
        self.setup_widget_help(self.opt_kfx_reflow_fixed_layout)
        for spin in (self.custom_width, self.custom_height):
            spin._help = get_help('kfx_image_size')
            self.setup_widget_help(spin)

    def size_changed(self, *_):
        size = self.opt_kfx_image_size.currentData()
        self.custom.setVisible(size == CUSTOM)
        self.opt_kfx_image_quality.setDisabled(size == ORIGINAL)

    def get_value_handler(self, g):
        if g is self.opt_kfx_reflow_fixed_layout:
            return not g.isChecked()
        if g is self.opt_kfx_image_size:
            size = g.currentData()
            return f'{self.custom_width.value()}x{self.custom_height.value()}' if size == CUSTOM else size
        return Widget.get_value_handler(self, g)

    def set_value_handler(self, g, val):
        if g is self.opt_kfx_reflow_fixed_layout:
            g.setChecked(not val)
            return True
        if g is not self.opt_kfx_image_size:
            return False
        index = g.findData(val)
        if index < 0:
            width, _, height = val.partition('x')
            self.custom_width.setValue(int(width))
            self.custom_height.setValue(int(height))
            index = g.findData(CUSTOM)
        g.setCurrentIndex(index)
        return True

    def browse(self):
        folder = choose_dir(self, 'kfxconv kfx dictionaries', 'Choose the dictionaries folder')
        if folder and self.check_folder(folder):
            self.opt_kfx_dictionaries.setText(folder)

    def check_folder(self, folder):
        problem = dictionary_problem(folder)
        if problem:
            error_dialog(self, *problem, show=True)
        return not problem

    def pre_commit_check(self):
        """Calibre asks this when OK is clicked; False keeps the dialog open."""
        # None in the preferences and for several books at once: there is no one book to ask about.
        japanese = None
        if self.db is not None and self.book_id is not None:
            japanese = is_japanese(self.db.new_api.field_for('languages', self.book_id) or ())
        folder = self.opt_kfx_dictionaries.text().strip()
        if folder and japanese is not False and not self.check_folder(folder):
            return False
        if not japanese:
            return True
        if not folder:
            return self.convert_anyway(
                CONVERT_WITHOUT_DICTIONARY, 'Convert without a Japanese dictionary?',
                f'<p>This is a Japanese book, but no Japanese dictionary is set up. {NO_WORDS}</p>{SET_UP_DICTIONARY}')
        lone = lone_kindle_dictionary(folder)
        return not lone or self.convert_anyway(
            CONVERT_WITHOUT_IPADIC, 'Convert without the main dictionary?',
            f'<p>Your Kindle dictionary was found in:<br><b>{html.escape(lone)}</b></p>'
            '<p>This is a Japanese book, but the main dictionary <b>IPADIC</b> is missing. It splits Japanese text '
            'into words. Your Kindle dictionary helps it pick words you can look up, but cannot do this alone.</p>'
            f'<p>{NO_WORDS}</p>{ADD_IPADIC}')

    # The same check for Preferences > Plugins > Customize plugin.
    validate = pre_commit_check

    def convert_anyway(self, name, title, text):
        """Ask whether to convert, unless told under `name` not to ask again."""
        skipped = gprefs.get(SKIPPED_QUESTIONS) or ()
        if name in skipped:
            return True
        question = MessageBox(
            MessageBox.QUESTION, title, text,
            parent=self, show_copy_button=False, default_yes=False, yes_text='Convert anyway', no_text='Go back')
        question.toggle_checkbox.setText("Don't show this again")
        question.toggle_checkbox.setChecked(False)
        question.toggle_checkbox.setVisible(True)
        question.resize_needed.emit()
        if question.exec() != MessageBox.DialogCode.Accepted:
            return False
        if question.toggle_checkbox.isChecked():
            gprefs[SKIPPED_QUESTIONS] = [*skipped, name]
        return True
