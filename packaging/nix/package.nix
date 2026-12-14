# IcedCal, built from source. Used by flake.nix; also works with
# `callPackage ./packaging/nix/package.nix { }` from a nixpkgs checkout.
{
  lib,
  stdenv,
  rustPlatform,
  pkg-config,
  aws-lc,
  makeWrapper,
  wayland,
  libxkbcommon,
  vulkan-loader,
  libGL,
  # nixpkgs is moving the X11 libraries from `xorg.*` to the top level; take
  # either.
  xorg ? { },
  libx11 ? xorg.libX11,
  libxcursor ? xorg.libXcursor,
  libxi ? xorg.libXi,
  libxrandr ? xorg.libXrandr,
}:

let
  root = ../..;
  workspace = lib.importTOML (root + "/Cargo.toml");
  # winit and wgpu dlopen these, so nothing links them and the wrapper has to
  # put them on the library path.
  runtimeLibs = [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    libx11
    libxcursor
    libxi
    libxrandr
  ];
in
rustPlatform.buildRustPackage {
  pname = "icedcal";
  inherit (workspace.workspace.package) version;

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/crates")
      (root + "/packaging")
    ];
  };
  cargoLock.lockFile = root + "/Cargo.lock";
  cargoBuildFlags = [
    "--package"
    "icedcal-app"
  ];
  # CI runs the tests; some of them start mock servers, which the sandbox may
  # not allow on every platform.
  doCheck = false;

  # rustPlatform sets AWS_LC_SYS_USE_SYSTEM=1, so aws-lc-sys (rustls' crypto)
  # links nixpkgs' aws-lc, found through pkg-config, instead of building its own.
  nativeBuildInputs = [ pkg-config ] ++ lib.optionals stdenv.hostPlatform.isLinux [ makeWrapper ];
  buildInputs = [ aws-lc ];

  postInstall = lib.optionalString stdenv.hostPlatform.isLinux ''
    wrapProgram $out/bin/icedcal --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs}
    install -Dm644 packaging/linux/icedcal.desktop -t $out/share/applications
    install -Dm644 packaging/icons/icedcal.svg -t $out/share/icons/hicolor/scalable/apps
    for size in 32 64 128 256 512; do
      install -Dm644 packaging/icons/''${size}x''${size}.png \
        $out/share/icons/hicolor/''${size}x''${size}/apps/icedcal.png
    done
  '';

  meta = {
    description = "Calendar and tasks for CalDAV accounts";
    homepage = "https://github.com/iamwehi/IcedCal";
    license = lib.licenses.gpl3Plus;
    mainProgram = "icedcal";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
