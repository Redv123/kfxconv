# kfxconv

Converts ebooks to Kindle's KFX format, and back. It reads EPUB, KFX, AZW3, MOBI and PDF, and writes KFX, EPUB, AZW3 and Markdown.

- [`kfxconv`](./kfxconv/README.md): the converter, a command line program.
- [`calibre-plugin`](./calibre-plugin): adds KFX to Calibre's output formats.
- [`jxr`](./jxr/README.md): a standalone pure Rust JPEG XR encoder/decoder.

Vertical text, ruby and word segmentation of Japanese books are supported.

## Based on

This project is based on two others, and has since gone its own way:

- [boko](https://github.com/zacharydenton/boko) by Zachary Denton, the ebook converter it was forked from.
- [sidle](https://github.com/huangziwei/sidle) by Ziwei Huang, where that fork, named `bokai`, and `jxr` were developed. Its GUI app is not part of this project.

Compared with them, it fixes a number of problems with Chinese and Japanese typesetting, and adds Japanese word segmentation, so that selecting text on a Kindle picks out whole words to look up.

## Build

```sh
cargo build --profile fast -p kfxconv   # this computer, → target/fast/kfxconv
calibre-plugin/build.py                 # Calibre plugin, → target/kfxconv-calibre-<platform>.zip
./build-kindle.sh armhf                 # Kindle, → device/extensions/kfxconv/
```
