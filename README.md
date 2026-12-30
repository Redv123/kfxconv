# bokai 墨海

<p align="center">
<img src=".github/assets/bokai-icon.png" width="128" height="128"/>
</p>

[`bokai`](./bokai/README.md) converts ebooks. [`jxr`](./jxr/README.md) is a standalone pure Rust JPEG XR encoder/decoder.

## Based on

This project is based on two others, and has since gone its own way with a focus on Japanese books:

- [boko](https://github.com/zacharydenton/boko) by Zachary Denton, the ebook converter `bokai` was forked from.
- [sidle](https://github.com/huangziwei/sidle) by Ziwei Huang, where that fork and `jxr` were developed. Its GUI app is not part of this project.

## Build

```sh
cargo build --profile fast -p bokai   # this computer, → target/fast/bokai
./build-bokai.sh armhf                # Kindle, → device/extensions/bokai/
```
