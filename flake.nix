{
  description = "Sakti desktop, Rust, and Blood development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    blood-nix = {
      url = "github:grisetio/blood-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    forge = {
      url = "github:0xtlt/forge/a0458e3e42dde5c560ee73daf07a3cab49e8cc38";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, flake-utils, blood-nix, forge, ... }:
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
        patchNshCrate = name: sha256: patchFile:
          let
            package = "${name}-0.10.0";
            archive = pkgs.fetchurl {
              url = "https://static.crates.io/crates/${name}/${package}.crate";
              inherit sha256;
            };
          in pkgs.runCommand package { nativeBuildInputs = [ pkgs.patch ]; } ''
            mkdir -p "$out"
            tar -xzf ${archive} -C "$out" --strip-components=1
            patch -d "$out" -p1 --batch --fuzz=0 < ${patchFile}
          '';
        nshCore = patchNshCrate "nsh-core"
          "e2a258a017920ed63a90526a589d1e6623241469dc7a0820b21a0141696b1252"
          ./nix/patches/nsh-core-0.10.0-signal-diagnostics.patch;
        nshBase = patchNshCrate "nsh-base"
          "d5e582977347326a1ef67b09d8311a6fe4473e10c4163370d74d6add97eb5867"
          ./nix/patches/nsh-base-0.10.0-state-publication.patch;
        nshLinux = patchNshCrate "nsh-platform-linux"
          "fc0685b642b834bca957727c199a140ec4c5a13d0bc18e804f039554ae353ba4"
          ./nix/patches/nsh-platform-linux-0.10.0-popup-chrome.patch;
        nshLinuxHost = patchNshCrate "nsh-linux-host"
          "656b45e8d8f03beeb43bf81e933a244563c0cc4acb650d4c60a89bf2d0155e6d"
          ./nix/patches/nsh-linux-host-0.10.0-data-dir.patch;
        guardedCargo = pkgs.writeShellScriptBin "cargo" ''
          case "''${1-}" in
            -V|--version|-h|--help|metadata|locate-project|pkgid|tree)
              exec ${pkgs.cargo}/bin/cargo "$@"
              ;;
          esac
          echo "Direct Cargo commands are blocked in the Sakti dev shell." >&2
          echo "Use nix develop -c test-host <filter>, build-host, or forge." >&2
          exit 1
        '';
        localForge = pkgs.writeShellScriptBin "forge" ''
          export PATH="${pkgs.cargo}/bin:$PATH"
          exec ${pkgs.forge}/bin/forge "$@"
        '';
        testHost = pkgs.writeShellScriptBin "test-host" ''
          exec ${localForge}/bin/forge test --fast --locked -p sakti-host --build-jobs 2 -j 2 "$@"
        '';
        buildHost = pkgs.writeShellScriptBin "build-host" ''
          exec ${localForge}/bin/forge build --locked -p sakti-host --jobs 2 "$@"
        '';
        fmtCheck = pkgs.writeShellScriptBin "fmt-check" ''
          exec ${localForge}/bin/forge fmt --all -- --check
        '';
        nshCargo = pkgs.writeShellScript "sakti-nsh-cargo" ''
          for argument do
            case "$argument" in
              */apps/client/.nsh/rust/*)
                # NSH caches this binary across launches. Keep the patch
                # independent of the data directory chosen at runtime.
                exec ${localForge}/bin/forge \
                  --config "patch.crates-io.nsh-core.path='${nshCore}'" \
                  --config "patch.crates-io.nsh-base.path='${nshBase}'" \
                  --config "patch.crates-io.nsh-platform-linux.path='${nshLinux}'" \
                  --config "patch.crates-io.nsh-linux-host.path='${nshLinuxHost}'" "$@"
                ;;
            esac
          done
          exec ${localForge}/bin/forge "$@"
        '';
        shell = extras: extraAttrs: pkgs.mkShell ({
          packages = (with pkgs; [
            rustc cargo rustfmt clippy git pkg-config clang curl jq python3 bubblewrap libsecret
          ]) ++ extras;
        } // extraAttrs);
        production = import ./nix/package.nix {
          inherit pkgs nshRuntimeLibraries nshCore nshBase nshLinux;
          blood = blood-nix.packages.${system}.blood;
        };
      in {
        devShells.default = shell [
          blood-nix.packages.${system}.blood
          pkgs.forge testHost buildHost fmtCheck pkgs.uv pkgs.oxfmt pkgs.oxlint
          pkgs.util-linux pkgs.iproute2 pkgs.procps pkgs.nodejs production.reylo
        ] {
          CARGO = "${nshCargo}";
          SAKTI_CODEDB_BIN = "${production.codedb}/bin/codedb";
          # pkg-config inputs for the custom NSH Linux host and its GTK picker.
          buildInputs = nshRuntimeLibraries;
          shellHook = ''
            export PATH="${guardedCargo}/bin:${localForge}/bin:$PATH"
            # The upstream NSH Linux development host uses system libraries.
            export NIX_LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath nshRuntimeLibraries}''${NIX_LD_LIBRARY_PATH:+:$NIX_LD_LIBRARY_PATH}"
            # The native folder chooser reads GTK's compiled GSettings schema.
            export XDG_DATA_DIRS="${pkgs.gtk4}/share/gsettings-schemas/${pkgs.gtk4.name}''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
          '';
        };
        devShells.cargo = shell [ production.reylo ] {
          SAKTI_CODEDB_BIN = "${production.codedb}/bin/codedb";
        };
      } // pkgs.lib.optionalAttrs (system == "x86_64-linux") {
        packages = {
          default = production.sakti;
          sakti = production.sakti;
          sakti-host = production.host;
          sakti-host-blood = production.sakti-host-blood;
        };
      });
}
