# bokai 墨海

<p align="center">
<img src=".github/assets/bokai-icon.png" width="128" height="128"/>
</p>

[`bokai`](./bokai/README.md) converts ebooks. It is a Japanese-focused fork of [boko](https://github.com/zacharydenton/boko), taken from [sidle](https://github.com/huangziwei/sidle) without the sidle app. [`jxr`](./jxr/README.md) is a standalone pure Rust JPEG XR encoder/decoder.

## Build

```sh
cargo build --profile fast -p bokai   # this computer, → target/fast/bokai
./build-bokai.sh armhf                # Kindle, → device/extensions/bokai/
```
