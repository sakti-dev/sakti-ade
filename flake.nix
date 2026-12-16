{
  description = "Sakti Rust and Native Shell development environment";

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
        nshRuntimeLibraries = with pkgs; [
          cairo fontconfig glib graphene gtk4 harfbuzz libsoup_3 pango webkitgtk_6_0
        ];
        shell = extras: extraAttrs: pkgs.mkShell ({
          packages = (with pkgs; [
            rustc cargo rustfmt clippy git pkg-config clang curl jq python3 bubblewrap
          ]) ++ extras;
        } // extraAttrs);
      in {
        devShells.default = shell [ pkgs.forge pkgs.uv pkgs.oxfmt pkgs.oxlint pkgs.util-linux ] {
          # NSH uses CARGO for the Rust builds it starts internally.
          CARGO = "${pkgs.forge}/bin/forge";
          # pkg-config inputs for the custom NSH Linux host and its GTK picker.
          buildInputs = nshRuntimeLibraries;
          shellHook = ''
            # The upstream NSH Linux development host uses system libraries.
            export NIX_LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath nshRuntimeLibraries}''${NIX_LD_LIBRARY_PATH:+:$NIX_LD_LIBRARY_PATH}"
            # The native folder chooser reads GTK's compiled GSettings schema.
            export XDG_DATA_DIRS="${pkgs.gtk4}/share/gsettings-schemas/${pkgs.gtk4.name}''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
          '';
        };
        devShells.cargo = shell [] {};
      });
}
