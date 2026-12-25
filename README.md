# ZTE TUI

A terminal UI for the **ZTE U30 Pro** 5G router.

![ZTE TUI showing the connection from carrier to devices, with live download and upload graphs](docs/screenshot.png)

## Features

- Live download and upload speed, signal, battery and monthly data use
- Send USSD codes, answer their menus and read earlier replies
- Turn mobile data on or off and choose the network mode (5G, 4G, 3G)
- Set a monthly data limit and a warning level
- See connected devices, find one, block or unblock it
- Change the Wi-Fi name and password, or turn Wi-Fi off
- Battery protection and router restart
- Vim keys, arrow keys and mouse, with dark, light and 16-colour themes

## Install

With [Nix](https://nixos.org), on Apple Silicon Macs and on Intel or ARM Linux:

```sh
nix run github:ishaksebsib/zte-router-tui            # your router
nix run github:ishaksebsib/zte-router-tui -- --demo  # no router needed
```

Or add it to your flake:

```nix
inputs.zte-tui.url = "github:ishaksebsib/zte-router-tui";
```

```nix
environment.systemPackages = [
  inputs.zte-tui.packages.${pkgs.stdenv.hostPlatform.system}.default
];
```

For Home Manager, use `home.packages` instead. There is also an overlay, `overlays.default`, that adds `pkgs.zte-tui`.

Without Nix, with a recent Rust toolchain (Linux also needs `pkg-config` and the D-Bus development files):

```sh
cargo install --git https://github.com/ishaksebsib/zte-router-tui
```

## Use

Sign in with your router's password. Press `?` for all keys, and see `zte-tui --help` for options.

The router's HTTP API is described in [docs](docs/router-api.md).

ZTE TUI is not made or endorsed by ZTE.
