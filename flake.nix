{
  description = "sakti-code - Electron + SolidJS + Vite+ (vp) dev environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils, ... }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};

        # All runtime dependencies for Electron
        electronLibs = with pkgs; [
          # Core libraries
          glib
          gtk3
          nss
          nspr
          alsa-lib
          at-spi2-atk
          cups
          dbus
          expat

          # Graphics/OpenGL (provides libEGL.so.1, libGL.so.1, libGLESv2.so.2)
          libglvnd
          libgbm
          mesa
          libGL
          libGLU
          libdrm
          libxkbcommon
          wayland
          vulkan-loader

          # X11
          xorg.libX11
          xorg.libXcomposite
          xorg.libXdamage
          xorg.libXext
          xorg.libXfixes
          xorg.libXrandr
          xorg.libXcursor
          xorg.libXi
          xorg.libXScrnSaver
          libxcb

          # Fonts and UI
          cairo
          pango
          liberation_ttf

          # Media
          ffmpeg

          # System/hardware
          systemd
          udev

          # C++ runtime for native modules
          gcc.cc.lib
          stdenv.cc.cc.lib
          stdenv.cc.cc

          # Additional dependencies for native modules
          zlib
          libgcc
        ];

        # Native module build tools
        nativeBuildTools = with pkgs; [ python3 gnumake pkg-config ];

      in {
        devShells.default = pkgs.mkShell {
          buildInputs = with pkgs; [
            git
          ] ++ nativeBuildTools ++ electronLibs;

          shellHook = ''
            # Library paths — Electron's bundled Chromium needs these at runtime
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath electronLibs}:$LD_LIBRARY_PATH"
            export PATH="${pkgs.lib.makeBinPath ([ pkgs.git ] ++ nativeBuildTools)}:$PATH"

            # Locale
            export LOCALE_ARCHIVE="${pkgs.glibcLocales}/lib/locale/locale-archive"

            # Electron configuration
            export ELECTRON_DISABLE_SECURITY_WARNINGS=true

            # Glibc compatibility (run nix-ld-style for downloaded binaries: electron, native .node)
            export NIX_LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath electronLibs}"
            export NIX_LD=${pkgs.glibc}/lib64/ld-linux-x86-64.so.2

            echo ""
            echo "🚀 sakti-code development environment"
            echo "   vp:       $(vp --version 2>/dev/null || echo 'n/a')"
            echo "   Node:     $(node --version 2>/dev/null || echo 'n/a')"
            echo "   Electron: (via node_modules — run: pnpm install)"
            echo "   Glibc:    ${pkgs.glibc.version}"
            echo ""
            echo "Available commands:"
            echo "   cd apps/desktop && vp run dev - Run the Electron app"
            echo "   vp run -r typecheck           - TypeScript checks"
            echo "   vp run -r test                - Run tests"
            echo ""
          '';
        };
      }
    );
}
