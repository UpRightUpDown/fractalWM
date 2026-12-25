# FractalWM

A window manager for Windows 11, written in Rust. [docs/design.md](docs/design.md) has the words, the parts, and the rules that keep windows safe.

## Checks

```
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

`tests/app.rs` runs the real program on a desktop that nobody sees. It needs a free `FractalWM.Running` lock, so quit an installed FractalWM first.

## Run it

`cargo run --release` works on the real screen and moves the user's windows once one is docked. Ask the user before you do that on their PC.

## Installer and release

- `iscc installer\fractalwm.iss` builds the installer from `target\release`. It needs [Inno Setup 6](https://jrsoftware.org/isinfo.php).
- `installer\test.ps1` installs and removes FractalWM for real. GitHub runs it. Don't run it on a PC that has FractalWM installed.
- To release, set the version in `Cargo.toml`, merge, then push the tag `v` plus that version to `main`'s commit. `release.yml` does the rest.
