# obs-gt-title

**English** | [日本語](README.ja.md)

A native OBS Studio plugin for rendering vMix GT Titles (`.gtzip` / `.gtxml`) directly on the GPU without a browser source. Edit text and fonts per TextBlock and trigger title storyboards directly from OBS Studio.

Supports Windows, macOS, and Linux.

## Features

- **Native rendering**: Composites and renders titles directly in the OBS graphics pipeline without a browser source
- **Live property editing**: Edit text and font settings for each `TextBlock` right from the OBS source properties
- **Storyboard playback**: Supports `TransitionIn`, `TransitionOut`, `DataChange`, `Continuous`, and multi-page (`Page1`–`PageN`) storyboards
- **Cross-platform**: Builds for Windows (with installer), macOS, and Linux
- **Localized UI**: Displays English by default and automatically switches to Japanese when OBS Studio is set to Japanese

## Installation

Download the latest installer or prebuilt binary from [GitHub Releases](https://github.com/KPA-DevTeam/obs-gt-title/releases):

- **Windows**: `obs-gt-title-<version>-windows-setup.exe` (or copy `obs_gt_title.dll` to `C:\Program Files\obs-studio\obs-plugins\64bit\`)
- **Linux**: `libobs_gt_title.so` (copy to `~/.config/obs-studio/plugins/obs-gt-title/bin/64bit/`)
- **macOS**: `libobs_gt_title.dylib` (copy to `~/Library/Application Support/obs-studio/plugins/obs-gt-title/bin/64bit/`)

After installing, restart OBS Studio, add a **GT Title** source, and select your `.gtzip` or `.gtxml` file.

## Building from Source

Requires Rust 1.98+, OBS Studio, and LLVM/Clang (for `bindgen`).

### Windows (PowerShell)
```powershell
cargo test -p gt-native-renderer
cargo build -p obs-gt-title --release
powershell -File scripts/install.ps1   # run as Administrator
```

### Linux
```sh
cargo test -p gt-native-renderer
cargo build -p obs-gt-title --release
sh scripts/install.sh
```

### macOS
```sh
export DYLD_FALLBACK_FRAMEWORK_PATH=/Applications/OBS.app/Contents/Frameworks
export DYLD_FALLBACK_LIBRARY_PATH=/Applications/OBS.app/Contents/Frameworks
cargo test -p gt-native-renderer
cargo build -p obs-gt-title --release
sh scripts/install.sh
```

## License

[GPL-2.0-only](LICENSE)
