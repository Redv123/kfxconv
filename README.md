# kfxconv

Converts ebooks to Kindle's KFX format, and back. It reads EPUB, KFX, AZW3 and MOBI, and writes KFX, EPUB, AZW3 and Markdown.

kfxconv is based on boko and sidle. It fixes a number of problems with Chinese and Japanese typesetting, and adds Japanese word segmentation, so that selecting text on a Kindle picks out whole words to look up. It also adds a Calibre plugin.

- [`kfxconv`](./kfxconv/README.md): the converter, a command line program.
- [`calibre-plugin`](./calibre-plugin): lets Calibre convert books to KFX, and KFX books to other formats.
- [`jxr`](./jxr/README.md): a standalone pure Rust JPEG XR encoder/decoder.

Vertical text, ruby and word segmentation of Japanese books are supported.

## Based on

This project is based on two others, and has since gone its own way:

- [boko](https://github.com/zacharydenton/boko) by Zachary Denton, the ebook converter it was forked from.
- [sidle](https://github.com/huangziwei/sidle) by Ziwei Huang, where that fork, named `bokai`, and `jxr` were developed. Its GUI app is not part of this project.

## Download

Get the zip for your system from the [Releases](https://github.com/Redv123/kfxconv/releases) page.

## Use in Calibre

This needs Calibre 6 or later.

1. In Calibre, open Preferences → Plugins → Load plugin from file and choose the zip you downloaded. Calibre installs it directly from the zip.
2. Restart Calibre.
3. Select a book, click Convert books, and set the output format at the top right to KFX.

To change the defaults, select KFXConv Output in Preferences → Plugins and click Customize plugin.

### Adding KFX books

You can also add KFX books to Calibre and convert them to EPUB or another format. A KFX book with DRM cannot be converted. If you add it from a connected Kindle, Calibre still shows its title, authors and cover.

If the KFX Input plugin is installed and enabled, Calibre uses it for KFX books instead, because it supports more kinds of them. This plugin then only converts books to KFX.

### Japanese dictionary

To have selecting text in a Japanese book pick out whole words, download `kfxconv-japanese-dictionary.zip` from the [Releases](https://github.com/Redv123/kfxconv/releases) page and unzip it. You get a folder named `dictionaries`. Set **Japanese dictionaries folder** on the KFX output page of the conversion dialog to it. Without the dictionary, Japanese books still convert, but selecting text does not pick out whole words.

If you have your own Kindle Japanese dictionary (`.azw` or `.mobi`), you can add it too. Put it in the `japanese` folder inside `dictionaries`, next to the `ipadic` folder. kfxconv reads the list of words in your dictionary and splits the text of the book to match it. When you then select a word on your Kindle, it is more likely to show a definition. kfxconv still needs the `ipadic` folder, so do not delete it.

## Use on the command line

Unzip the download and run the `kfxconv` in it. The extension of the output file sets the format:

```sh
kfxconv convert book.epub book.kfx                 # EPUB to KFX
kfxconv convert book.kfx book.epub                 # and back
kfxconv convert book.epub book.kfx --grayscale     # black-and-white pictures, a smaller book
kfxconv convert book.epub book.kfx --keep-images   # pictures at their original size and quality
kfxconv info book.kfx                              # show metadata and structure
kfxconv info book.kfx --metadata-only --cover cover.jpg   # only the metadata, and save the cover
```

`kfxconv convert --help` lists every option, and the [`kfxconv` README](./kfxconv/README.md) covers the other commands.

For Japanese books, download the same dictionary as [above](#japanese-dictionary) and put the `dictionaries` folder next to the `kfxconv` program. It is found by itself, with nothing to set.

## Build

With [Rust](https://rustup.rs) installed, run the command for what you need in the repository root:

| | Command | Output |
|---|---|---|
| Command line program | `cargo build --profile fast -p kfxconv` | `target/fast/kfxconv` |
| Zip for Calibre and the command line | `python3 calibre-plugin/build.py` | `target/kfxconv-<version>-<platform>.zip` |
| Kindle program | `./build-kindle.sh armhf` | `device/extensions/kfxconv/` |

The Kindle program runs on a jailbroken Kindle, and its build needs [some setup](./kfxconv/README.md#build) first.
