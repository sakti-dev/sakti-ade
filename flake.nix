{
  description = "Sakti Rust development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    forge = {
      url = "github:0xtlt/forge/3d67651fed3d7c99d6664f549d66b2c7a3504063";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, flake-utils, forge, ... }:
    flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" ] (system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [
            # Match the native libraries selected by the nixpkgs Cargo hooks.
            (final: prev: forge.overlays.default (final // {
              makeRustPlatform = toolchain:
                let platform = final.makeRustPlatform toolchain;
                in platform // {
                  buildRustPackage = args: platform.buildRustPackage (args // {
                    nativeBuildInputs = (args.nativeBuildInputs or []) ++ [ final.pkg-config ];
                    buildInputs = (args.buildInputs or []) ++ [ final.zstd final.aws-lc ];
                  });
                };
            }) prev)
          ];
        };
        shell = extras: pkgs.mkShell {
          packages = (with pkgs; [
            rustc cargo rustfmt clippy git pkg-config clang curl jq python3
          ]) ++ extras;
          buildInputs = [ pkgs.gtk4 ];
        };
      in {
        devShells.default = shell [ pkgs.forge ];
        devShells.cargo = shell [];
      });
}
