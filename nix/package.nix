{
  lib,
  stdenv,
  rustPlatform,
  pkg-config,
  dbus,
}:

let
  manifest = (lib.importTOML ../Cargo.toml).package;
in
rustPlatform.buildRustPackage {
  pname = manifest.name;
  inherit (manifest) version;

  # Only what the build reads, so that editing docs does not rebuild anything.
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.lock
      ../Cargo.toml
      ../src
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  strictDeps = true;

  # Linux keeps the saved password in the Secret Service, which is reached over D-Bus.
  nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [ pkg-config ];
  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ dbus ];

  # The tests talk to a fake router on localhost.
  __darwinAllowLocalNetworking = true;

  meta = {
    description = "Terminal control panel for the ZTE U30 Pro 5G router";
    homepage = "https://github.com/ishaksebsib/zte-router-tui";
    license = lib.licenses.mit;
    mainProgram = "zte-tui";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
