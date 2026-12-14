# TRAY

**Mounting discs is easy.** Tray is a Windows app that mounts disc images as normal drive letters. It includes a desktop library for everyday use and a command-line backend for scripts.

Tray is version 0.1.0. Public release, issue-tracker, and contribution channels are not set up yet. It was tested on Windows 11 x64; other Windows versions were not tested.

![Tray's main window with a demo BIN/CUE image mounted](shots/tray-demo.png)

*Tray on Windows 11 with a demo BIN/CUE image mounted read-only.*

## Features

- Mount ISO images directly through Windows' built-in virtual-disk support.
- Mount BIN/CUE images without converting them by hand. Tray extracts the data track and caches a mountable ISO.
- Keep mounts read-only and available until you eject them.
- Use the CLI for scripts, including JSON output from `tray list`, or the GUI for drag-and-drop, search, and a disc library.
- Inspect a disc before mounting: format, sector mode, track count, volume label, size, and root files.
- Reuse converted images from the cache instead of extracting them again.
- On the tested machine, no additional driver, background service, or elevation prompt was needed.

## Supported disc images

| Input | What Tray does | Verification |
| --- | --- | --- |
| `.iso` (ISO 9660) | Mounts directly through Windows' virtual-disk provider. | Verified: mounted an ISO, read its root, and ejected it. |
| `.bin` + `.cue` | Reads the cue sheet, selects the data track, extracts 2048-byte sectors, and mounts the cached ISO. | Verified with MODE1/2352 BIN/CUE images. |
| Raw `.bin` / `.img` | Probes for ISO 9660 or UDF without a cue sheet. | Raw BIN detection verified; IMG uses the same probe. |
| `.ccd` + `.img`, `.mdf` + `.mds`, `.nrg` | Probes the image for a data track and extracts it. | Implemented; not sample-tested. |

UDF `.iso` images are detected and passed to the same Windows provider; UDF was not sample-tested here. Audio-only cue sheets are rejected because there is no filesystem to mount. Copy-protected discs are not bypassed.

## Get started

### Ready-to-run builds

Download the `tray-windows-x64` artifact from the latest **Build** workflow run on GitHub, then unzip it. The artifact contains:

| Build | File |
| --- | --- |
| GUI | `Tray.exe` |
| CLI | `cli\tray.exe` |

Run the commands below from the folder where you unzipped the artifact. If you build from source instead, the executables are in `target\release`.

### Open the GUI

1. Double-click `Tray.exe`.
2. Add images with **Add disc** or **Scan folder**, or drag images and folders onto the window.
3. Select a disc and choose **Mount disc**.
4. Choose **Eject** when you are finished.

Keyboard shortcuts: `Enter` mounts or ejects the selected disc, `Space` ejects, `Ctrl+O` adds images, and `Ctrl+F` focuses search.

### Mount from the CLI

From the unzipped artifact folder:

```powershell
.\cli\tray.exe mount "C:\discs\my-disc.cue"
```

Replace the sample path with your own image. Windows assigns the drive letter; Tray prints it along with the volume label and mount method. The drive letter depends on which letters are free.

Example output from a test BIN/CUE mount:

```text
  ● TRAY  mounting discs is easy
  ✓ mounted at G:
  DEMO_DISC  Demo Disc
  BIN/CUE · MODE1/2352 → ISO · 56.0 KB · native
```

Eject the disc when you are done:

```powershell
.\cli\tray.exe eject
```

To test a complete cycle without leaving a disc mounted:

```powershell
.\cli\tray.exe doctor --mount-test "C:\discs\my-disc.cue"
```

This converts the image if needed, mounts it, reads the drive root, and ejects it. Add `--json` to `tray list` for machine-readable output. Tray exits with code `0` on success, `1` on failure, and `2` for command-line usage errors.

## Commands

The commands below use `tray` as shorthand for `cli\tray.exe` in the unzipped artifact (or `target\release\tray.exe` after a local build).

| Command | What it does |
| --- | --- |
| `tray mount <image>` | Mount a disc image. |
| `tray eject [drive]` | Eject the selected disc, or use `--all` for every mounted disc. |
| `tray list [--json]` | Show mounted discs and their drive letters. |
| `tray info <image>` | Show format, sector mode, tracks, size, volume label, and root files. |
| `tray library scan <folder>` | Recursively add images to the GUI library. |
| `tray gui --screenshot <png>` | Render the GUI to a PNG and exit. |
| `tray cache [--clear]` | Show or clear the converted-image cache. |
| `tray doctor [--mount-test <image>]` | Check the environment or run a full mount test. |

Other `tray library` subcommands add, list, and remove entries. Run `tray --help` for all available flags.

## Requirements

- **Windows 11 x64** was used for testing. Other Windows versions were not tested.
- **Disk space** for converted BIN/CUE images: roughly the size of the resulting ISO.
- **No additional driver or background service** is installed. Tray opens images read-only.
- **Mount privileges:** no elevation prompt appeared during the verified mounts. If Windows' native path is unavailable, Tray falls back to Explorer's mount path.

## Build from source

Tray builds with Rust stable and the MSVC toolchain. Release builds use Rust 1.98.0 on Windows 11 x64.

From the project root:

```powershell
cargo build --release
```

This produces `target\release\tray.exe` for the CLI and `target\release\tray-gui.exe` for the GUI. The CI workflow runs the same build and uploads the renamed executables as the `tray-windows-x64` artifact. Run the regression suite with `cargo test`.

## How mounting works

Windows can mount an ISO, but not the raw 2352-byte sectors stored in a BIN/CUE image. For those images, Tray reads the cue sheet, extracts the 2048-byte data track, and writes a cached ISO. It then attaches that ISO read-only through Windows' virtual-disk support. The cache lets later mounts reuse the extracted ISO instead of repeating the extraction. Tray never modifies the source image.

## Files Tray creates

| Location | Contents |
| --- | --- |
| `%LOCALAPPDATA%\Tray\cache` | Converted `.iso` files and small JSON sidecars. Safe to delete, or clear with `tray cache --clear`. |
| `%APPDATA%\Tray\library.json` | The GUI's disc library. |
| `%APPDATA%\Tray\mounts.json` | Mount records used to list and eject discs. |

Tray has no required environment variables or settings file.

## Troubleshooting

- Run `tray doctor` to check the environment. Run `tray doctor --mount-test <image>` to verify conversion, mounting, root access, and ejecting in one go.
- If both mount paths fail, the error reports the native and shell failures separately. `tray list` shows the drive letters Tray has recorded.
- Audio CDs are not supported because they have no filesystem to mount.
- If a raw image is not recognized, Tray reports that no ISO 9660 or UDF filesystem was found. CCD/IMG, MDF/MDS, and NRG support is implemented but has not been tested with sample files here.

## Verification

The core flows in this README were exercised on Windows 11 x64. BIN/CUE images were converted, mounted, root-read, and ejected. A pre-converted ISO was also mounted directly and ejected. The GUI's `Enter`/`Space` mount and eject path was exercised through the real window. The GUI's add/scan controls and drag-and-drop were not separately exercised. The unit suite (`cargo test`) covers CUE parsing, ISO 9660 detection and probing, byte-for-byte raw-sector conversion, CLI helpers, and mount helpers; it passes. The screenshot is a capture from the release build using a synthetic test image generated by [scripts/make_demo_disc.py](scripts/make_demo_disc.py).

## Limitations

- Windows only. Only Windows 11 x64 was tested.
- Audio CDs cannot be mounted.
- Copy protection and DRM are not bypassed.
- CCD/IMG, MDF/MDS, NRG, and UDF support is implemented but not sample-tested.
- Mounts are read-only.
- Converting a BIN/CUE image requires free disk space for the cached ISO.

## License

MIT. See [LICENSE](LICENSE).
