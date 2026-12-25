# ZTE TUI

A terminal control panel for the ZTE U30 Pro 5G router.

Your connection is drawn as one line, from your carrier to your devices. Walk along it to see how things are, and open
any stop to change it.

```
 1 CODES        2 CARRIER      3 ROUTER       4 WI-FI        5 DEVICES
 ready          ▂▃▅▆· 4G+      53% charging   Example-5G     6 connected
 ◆╌╌╌╌╌╌╌╌╌╌╌╌╌╌◆━━━━━━━━━▸━━━━◆━━━━━━━━━━▸━━━◆━━━━━━━━━━━▸━━◆
```

- **Codes:** send any USSD code, answer menus, and read earlier replies.
- **Carrier:** signal, mobile data, network mode, monthly limit and warning.
- **Router:** battery, battery protection, restart.
- **Wi-Fi:** on or off, name, password.
- **Devices:** who is connected; filter, block and unblock.

## Run it

With [Nix](https://nixos.org):

```sh
nix develop -c cargo run --release
```

Or with a recent Rust toolchain, `cargo run --release`. Linux also needs the D-Bus development files for the keychain.

Try it without a router:

```sh
cargo run --release -- --demo
```

`zte-tui --help` lists every option, such as `--host`, `--theme light` and `--no-motion`. The terminal needs at least
80 by 24 characters.

## Keys

| Key | Does |
|---|---|
| `h` `l`, `Tab`, `1` to `5` | Move along the line |
| `j` `k` | Move inside a stop |
| `Enter`, `Esc` | Open or change, go back |
| `*` or `#` | Dial a code |
| `/` | Find a device |
| `:` | Run a command by name |
| `u` | Undo the last change |
| `?` | All keys |
| `q` | Quit |

Arrow keys and the mouse work too.

## Good to know

- Your password stays in memory unless you choose to save it in the system keychain. Five wrong tries lock the router's
  sign-in for a while, so ZTE TUI never repeats a password that was refused.
- The router's own web page uses plain HTTP, so ZTE TUI has to as well.
- Changing the Wi-Fi name or password, or turning Wi-Fi off, disconnects you if you are on that Wi-Fi.
- Blocking the computer you are using is refused.
- Some codes buy things. ZTE TUI sends nothing until you press Enter on it or click a menu option.

## How it is built

- `src/router/`: talks to the router on its own thread.
- `src/ui/`: draws the screen and handles keys.
- `src/demo.rs`: a pretend router.
- `src/contract.rs`: the messages between them.
- `docs/`: the router's HTTP API, worked out from its web page and a real U30 Pro.
- `design/c/index.html`: the interactive prototype the screen follows, under its first name, Longwire.

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

The tests use a fake router. One more test talks to a real one. It reads, sends `*#43#`, and writes two settings back
unchanged:

```sh
ZTE_PASSWORD=... cargo test live -- --ignored --nocapture
```

ZTE TUI is not made or endorsed by ZTE.
