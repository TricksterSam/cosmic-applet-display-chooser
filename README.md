# COSMIC Display Chooser

A COSMIC panel or dock applet for configuring connected displays on Pop!_OS 26.04.
It provides resolution, refresh rate, variable refresh rate, scale, orientation,
mirroring and extended-desktop coordinates. Display availability and supported
modes come from the compositor.

## Install

### Download for Pop!_OS 26.04

Download the `amd64.deb` package from the
[latest release](https://github.com/TricksterSam/cosmic-applet-display-chooser/releases/latest),
then install it from the download directory:

```sh
sudo apt install ./cosmic-display-chooser_0.1.0_amd64.deb
```

The package is for 64-bit x86 systems and installs the required runtime
dependencies. If you previously installed from source using the default
prefix, run `make uninstall` in the source directory first so the older local
applet does not override the packaged version.

### Build from source

Install the Rust toolchain and the system development libraries required by
[libcosmic](https://github.com/pop-os/libcosmic), then run:

```sh
make install
```

This installs to `~/.local`.
To install elsewhere, pass an absolute prefix, for example
`make install PREFIX=/usr/local` (with the permissions required for that path).
Remove it with `make uninstall`, using the same prefix.

After either installation, open **Settings > Desktop > Panel > Applets** or
**Settings > Desktop > Dock > Applets**, and add **Display Chooser**. The applet
can be added to either or both. If it is not listed, log out and back in.

## Use

Expand a setting to see its choices; selecting one applies it
immediately. A separate confirmation window appears: choose **Keep changes**
within 20 seconds, or the previous configuration is restored. Closing the
window or the applet also reverts the change. Restoration can fail if displays
are disconnected or the compositor rejects the old configuration. Use
**Display Settings** for additional options.

When multiple displays are connected, expand **Display arrangement** and drag
an extended display to reposition it. **Mirroring** lets you project the selected
display to another display or mirror another display. Press Enter to commit a
custom scale value. Refresh rereads the current configuration; avoid changing
displays simultaneously in another applet or System Settings while confirmation
is pending.

## Development

Run `cargo test --locked`. In a running COSMIC Wayland session,
`cargo test --locked -- --include-ignored` also tests read-only discovery.
The lockfile and pinned upstream revisions keep the applet build reproducible.
