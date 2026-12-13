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

      # For a NixOS configuration: nixpkgs.overlays = [ icedcal.overlays.default ];
      overlays.default = final: _prev: {
        icedcal = final.callPackage ./packaging/nix/package.nix { };
      };
    };
}
