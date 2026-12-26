{
  description = "IcedCal, a calendar for CalDAV accounts";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: rec {
        icedcal = pkgs.callPackage ./packaging/nix/package.nix { };
        default = icedcal;
      });

<<<<<<< Updated upstream
      # winit and wgpu dlopen the windowing and GPU libraries at run time. The
      # packaged app gets them through a wrapper script; a plain `cargo run` on
      # NixOS needs this shell so the libraries are on LD_LIBRARY_PATH.
=======
>>>>>>> Stashed changes
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell (
          {
            packages = with pkgs; [
<<<<<<< Updated upstream
              aws-lc
              cargo
              clippy
              pkg-config
              rustc
              rustfmt
            ];
=======
              cargo
              rustc
              clippy
              rustfmt
            ];
            nativeBuildInputs = with pkgs; [
              pkg-config
            ];
            buildInputs = with pkgs; [
              aws-lc
            ];
            AWS_LC_SYS_USE_SYSTEM = "1";
>>>>>>> Stashed changes
          }
          // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
              wayland
              libxkbcommon
              vulkan-loader
              libGL
              libx11
              libxcursor
              libxi
              libxrandr
            ]);
          }
        );
      });

      # For a NixOS configuration: nixpkgs.overlays = [ icedcal.overlays.default ];
      overlays.default = final: _prev: {
        icedcal = final.callPackage ./packaging/nix/package.nix { };
      };
    };
}
