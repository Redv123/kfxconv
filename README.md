# kfxconv

Converts ebooks to Kindle's KFX format, and back. It reads EPUB, KFX, AZW3, MOBI and PDF, and writes KFX, EPUB, AZW3 and Markdown. A PDF converts to KFX only.

kfxconv is based on boko and sidle. It fixes a number of problems with Chinese and Japanese typesetting, and adds Japanese word segmentation, so that selecting text on a Kindle picks out whole words to look up. It also adds a Calibre plugin.

- [`kfxconv`](./kfxconv/README.md): the converter, a command line program.
- [`calibre-plugin`](./calibre-plugin): adds KFX to Calibre's output formats.
- [`jxr`](./jxr/README.md): a standalone pure Rust JPEG XR encoder/decoder.

Vertical text, ruby and word segmentation of Japanese books are supported.

## Based on

This project is based on two others, and has since gone its own way:

- [boko](https://github.com/zacharydenton/boko) by Zachary Denton, the ebook converter it was forked from.
- [sidle](https://github.com/huangziwei/sidle) by Ziwei Huang, where that fork, named `bokai`, and `jxr` were developed. Its GUI app is not part of this project.

## Use in Calibre

The plugin needs Calibre 6 or later. It carries its own copy of `kfxconv`, so there is nothing else to install.

1. Build the plugin with `calibre-plugin/build.py` (see [Build](#build)).
2. In Calibre, open Preferences → Plugins → Load plugin from file, choose `kfxconv-calibre-<platform>.zip`, and restart Calibre.
3. Select a book, click Convert books, and set the output format at the top right to KFX.

The KFX output page of the conversion dialog has these options:

- **Fit pictures to**: the screen larger pictures are scaled down to, a Kindle Paperwhite's by default. It can also keep the original resolution.
- **Picture quality**: 1 to 100, 85 by default. Lower makes a smaller book.
- **Turn pictures black-and-white**: makes a smaller book for a grayscale Kindle.
- **Japanese dictionaries folder**: see [below](#japanese-dictionary).

To change the defaults, select KFXConv Output in Preferences → Plugins and click Customize plugin.

### Japanese dictionary

To have selecting text in a Japanese book pick out whole words, download the dictionary from the [Releases](https://github.com/Redv123/kfxconv/releases) page and unzip it. You get a folder named `dictionaries`. Set **Japanese dictionaries folder** to it. Without the dictionary, Japanese books still convert.

For more accurate word segmentation, also put your own Kindle Japanese dictionary (`.azw` or `.mobi`) directly in the `dictionaries` folder. Its index is read automatically, so that the words selected are ones the dictionary has an entry for.

## Use on the command line

Build `kfxconv` first (see [Build](#build)). The extension of the output file sets the format:

```sh
kfxconv convert book.epub book.kfx                 # EPUB to KFX
kfxconv convert book.kfx book.epub                 # and back
kfxconv convert book.epub book.kfx --grayscale     # black-and-white pictures, a smaller book
kfxconv convert book.epub book.kfx --keep-images   # pictures at their original size and quality
kfxconv info book.kfx                              # show metadata and structure
```

`kfxconv convert --help` lists every option, and the [`kfxconv` README](./kfxconv/README.md) covers the other commands.

For Japanese books, download the same dictionary as [above](#japanese-dictionary) and put the `dictionaries` folder next to the `kfxconv` program. It is found by itself, with nothing to set.

## Build

With [Rust](https://rustup.rs) installed, run the command for what you need in the repository root:

| | Command | Output |
|---|---|---|
| Command line program | `cargo build --profile fast -p kfxconv` | `target/fast/kfxconv` |
| Calibre plugin | `python3 calibre-plugin/build.py` | `target/kfxconv-calibre-<platform>.zip` |
| Kindle program | `./build-kindle.sh armhf` | `device/extensions/kfxconv/` |

The Kindle program runs on a jailbroken Kindle, and its build needs [some setup](./kfxconv/README.md#build) first.
