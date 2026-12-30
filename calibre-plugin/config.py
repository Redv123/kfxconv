# SPDX-License-Identifier: GPL-3.0-or-later
"""The KFX output page of Calibre's conversion dialog."""

from calibre.gui2 import choose_dir
from calibre.gui2.convert import Widget
from qt.core import QCheckBox, QComboBox, QFormLayout, QHBoxLayout, QLabel, QLineEdit, QPushButton, QSpinBox, QWidget

CUSTOM = 'custom'
ORIGINAL = 'original'
SIZES = (
    ('Kindle Paperwhite / Oasis (1264 × 1680)', '1264x1680'),
    ('Kindle Scribe (1860 × 2480)', '1860x2480'),
    ('Custom size', CUSTOM),
    ('Keep original resolution', ORIGINAL),
)


class PluginWidget(Widget):
    TITLE = 'KFX output'
    HELP = 'Options specific to KFX output'
    COMMIT_NAME = 'kfxconv_output'
    ICON = 'mimetypes/kfx.png'

    def __init__(self, parent, get_option, get_help, db=None, book_id=None):
        Widget.__init__(self, parent, ['kfx_image_size', 'kfx_image_quality', 'kfx_grayscale', 'kfx_dictionaries'])
        self.db, self.book_id = db, book_id
        self.initialize_options(get_option, get_help, db, book_id)

    def setupUi(self, _):
        form = QFormLayout(self)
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
        for spin in (self.custom_width, self.custom_height):
            spin._help = get_help('kfx_image_size')
            self.setup_widget_help(spin)

    def size_changed(self, *_):
        size = self.opt_kfx_image_size.currentData()
        self.custom.setVisible(size == CUSTOM)
        self.opt_kfx_image_quality.setDisabled(size == ORIGINAL)

    def get_value_handler(self, g):
        if g is self.opt_kfx_image_size:
            size = g.currentData()
            return f'{self.custom_width.value()}x{self.custom_height.value()}' if size == CUSTOM else size
        return Widget.get_value_handler(self, g)

    def set_value_handler(self, g, val):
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
        if folder:
            self.opt_kfx_dictionaries.setText(folder)
