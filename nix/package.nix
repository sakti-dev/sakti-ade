{ pkgs, blood, nshRuntimeLibraries, nshCore, nshBase, nshLinux }:
let
  inherit (pkgs) lib;
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  runtimeTools = with pkgs; [ git uv nodejs bubblewrap libsecret ];
  codedbAsset = if pkgs.stdenv.hostPlatform.isAarch64 then {
    name = "codedb-linux-arm64";
    sha256 = "2d22727fc19df2e361ba200ff6fddfeaa68a32c866ea8a4bd7f74ffd2e216b54";
  } else {
    name = "codedb-linux-x86_64";
    sha256 = "c79f0175b3e32fb45f4991bb6721b4b9ceb26419831a1baeddddf2b5c920f5d8";
  };
  codedbSource = pkgs.fetchurl {
    url = "https://github.com/justrach/codedb/releases/download/v0.2.5866/${codedbAsset.name}";
    inherit (codedbAsset) sha256;
  };
  codedb = pkgs.runCommand "sakti-codedb-0.2.5866" {} ''
    install -Dm755 ${codedbSource} "$out/bin/codedb"
  '';
  reylo = pkgs.stdenvNoCC.mkDerivation {
    pname = "reylo";
    version = "0.13.0";
    src = pkgs.fetchurl (if pkgs.stdenv.hostPlatform.isAarch64 then {
      url = "https://registry.npmjs.org/@reylosql/engine-linux-arm64/-/engine-linux-arm64-0.13.0.tgz";
      sha256 = "bdc446ab646725be5776693da90280ead1df1b6d1c84a4116cf56b92c97a3469";
    } else {
      url = "https://registry.npmjs.org/@reylosql/engine-linux-x64/-/engine-linux-x64-0.13.0.tgz";
      sha256 = "3855bf2e26c0fc8f3a4a1b23744d3ea13f1152b29db9e336ed4ef7ef0672c222";
    });
    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [ pkgs.stdenv.cc.cc.lib ];
    installPhase = ''
      install -Dm755 bin/reylo "$out/bin/reylo"
    '';
  };

  # Pinned upstream inputs for the Blood Host package. Keep the revisions in
  # sync with apps/host-blood/package.lock and psychoscript-helper/build.sh.
  psychoscriptSource = pkgs.fetchFromGitHub {
    owner = "anomalyco";
    repo = "psychoscript";
    rev = "430022e57b26604c9ea329e3c05abd0f8b3e83ba";
    hash = "sha256-MxYbXdfJmPtRSyCfMDllL2JDvoNOEl9MTTQ91T/EvVY=";
  };
  bloodRegexSource = pkgs.fetchFromGitHub {
    owner = "anomalyco";
    repo = "blood";
    rev = "c28f09053cb2fdabfd3bd6ee6aa8222ad3614309";
    hash = "sha256-mNEDNGkjpdnr6GSf2+1aE/WUVuHYuYtnAm8KtZ4uTrk=";
  };
  bsqliteSource = pkgs.fetchgit {
    url = "https://github.com/anomalyco/blood.git";
    rev = "c28f09053cb2fdabfd3bd6ee6aa8222ad3614309";
    leaveDotGit = true;
    sha256 = "sha256-7orOnZYMZQuOj59oZ4hmfYthmuQDb7df6oMO2QB0DD0=";
  };
  # Pinned prebuilt AWS-LC archive declared by pkg/tls/awslc in Blood v0.0.30.
  awslcAsset = if pkgs.stdenv.hostPlatform.isAarch64 then {
    name = "awslc-5.19.0-1-linux-arm64.tar.gz";
    sha256 = "8d3902b923943a9a4cf76be7bf098371cb8715a414f749769859d94f01a56699";
  } else {
    name = "awslc-5.19.0-1-linux-x64.tar.gz";
    sha256 = "eca8d3abe9fdde789e2a13c6585b7289cbd0a63378c9756216a3efc41cf80597";
  };
  awslcArchive = pkgs.fetchurl {
    url = "https://anoma.ly/release/awslc/files/${awslcAsset.sha256}/${awslcAsset.name}";
    inherit (awslcAsset) sha256;
  };

  host = pkgs.rustPlatform.buildRustPackage {
    pname = "sakti-host";
    inherit version;
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../apps/host ../apps/host-blood/iroh ../contracts ../crates ];
    };
    cargoLock.lockFile = ../Cargo.lock;
    cargoBuildFlags = [ "-p" "sakti-host" "-p" "sakti-codemode-helper" ];
    # Host CI covers the subprocess integration tests.
    doCheck = false;
    nativeBuildInputs = [ pkgs.makeWrapper pkgs.pkg-config pkgs.clang ];
    buildInputs = [ pkgs.sqlite pkgs.aws-lc pkgs.zstd ];
    postFixup = ''
      wrapProgram "$out/bin/sakti-host" --suffix PATH : ${lib.makeBinPath runtimeTools} \
        --set-default SAKTI_CODEDB_BIN ${codedb}/bin/codedb
    '';
    meta.mainProgram = "sakti-host";
  };

  hostBloodLibrary = pkgs.stdenv.mkDerivation {
    pname = "sakti-host-blood-library";
    inherit version;
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../workspace.blood
        ../package.lock
        ../apps/host-blood/package.blood
        ../apps/host-blood/src
        ../apps/workspace-layer/package.blood
        ../apps/workspace-layer/src
        ../packages/eval-trace/package.blood
        ../packages/eval-trace/src
        ../packages/sakti-eval-sdk/package.blood
        ../packages/sakti-eval-sdk/src
      ];
    };
    nativeBuildInputs = [ blood pkgs.git ];
    buildPhase = ''
      runHook preBuild
      export HOME="$TMPDIR/home" BLOOD_TOOLCHAIN=local
      export BLOOD_PKG_CACHE="$TMPDIR/blood-pkgs"
      mkdir -p "$HOME" "$BLOOD_PKG_CACHE" "$TMPDIR/official" "$TMPDIR/build"
      cp -R ${bsqliteSource}/. "$TMPDIR/official"
      chmod -R u+w "$TMPDIR/official"
      git -C "$TMPDIR/official" tag -f v0.0.30 HEAD
      export BLOOD_PKG_OFFICIAL_REPO="file://$TMPDIR/official"
      # Pre-stage pkg/tls/awslc native archive for offline builds.
      awslc_stage="$TMPDIR/awslc-stage"
      awslc_slot="$BLOOD_PKG_CACHE/native/${awslcAsset.sha256}"
      mkdir -p "$awslc_stage" "$awslc_slot"
      tar -xzf ${awslcArchive} -C "$awslc_stage"
      if [ -d "$awslc_stage/include" ] || [ -d "$awslc_stage/lib" ]; then
        cp -R "$awslc_stage/." "$awslc_slot/"
      else
        cp -R "$awslc_stage"/*/. "$awslc_slot/"
      fi
      printf '%s\n' '${awslcAsset.sha256}' > "$awslc_slot/.archive-sha256"
      cp -R "$src/." "$TMPDIR/build"
      chmod -R u+w "$TMPDIR/build"
      cd "$TMPDIR/build"
      blood pkg fetch
      export BLOOD_OFFLINE=1
      blood load --stage-only .
      blood build host_blood.main -o sakti-host-blood
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      install -Dm755 sakti-host-blood "$out/bin/sakti-host-blood"
      runHook postInstall
    '';
  };

  psychoscriptHelper = pkgs.stdenv.mkDerivation {
    pname = "sakti-psychoscript-helper";
    inherit version;
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../apps/host-blood/psychoscript-helper
        ../apps/host-blood/src/contracts/codemode.blood
        ../apps/host-blood/src/toolkits/codemode
      ];
    };
    nativeBuildInputs = [ blood ];
    buildPhase = ''
      runHook preBuild
      export HOME="$TMPDIR/home" BLOOD_TOOLCHAIN=local BLOOD_OFFLINE=1
      export BLOOD_PKG_CACHE="$TMPDIR/blood-pkgs"
      mkdir -p "$HOME" "$BLOOD_PKG_CACHE" "$TMPDIR/workspace"
      cp -R ${psychoscriptSource}/blood/. "$TMPDIR/workspace"
      chmod -R u+w "$TMPDIR/workspace"
      mkdir -p "$TMPDIR/workspace/pkg"
      cp -R ${bloodRegexSource}/pkg/regex "$TMPDIR/workspace/pkg/regex"
      cp -R ${bloodRegexSource}/pkg/verify "$TMPDIR/workspace/pkg/verify"
      chmod -R u+w "$TMPDIR/workspace/pkg"
      bash "$src/apps/host-blood/psychoscript-helper/stage.sh" \
        "$TMPDIR/workspace" "$TMPDIR/sakti-psychoscript-helper"
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      install -Dm755 "$TMPDIR/sakti-psychoscript-helper" "$out/bin/sakti-psychoscript-helper"
      runHook postInstall
    '';
  };

  # Pure Rust Iroh transport FFI library for the Blood Host (no Reylo, no sqlx).
  irohFfi = pkgs.rustPlatform.buildRustPackage {
    pname = "sakti-iroh-ffi";
    inherit version;
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../Cargo.toml
        ../Cargo.lock
        ../apps/host
        ../apps/host-blood/iroh-ffi
        ../contracts
        ../crates
      ];
    };
    cargoLock.lockFile = ../Cargo.lock;
    cargoBuildFlags = [ "-p" "sakti-iroh-ffi" ];
    doCheck = false;
    nativeBuildInputs = [ pkgs.pkg-config pkgs.clang ];
    buildInputs = [ pkgs.aws-lc pkgs.zstd ];
  };

  saktiHostBlood = pkgs.runCommand "sakti-host-blood-${version}" {
    nativeBuildInputs = [ pkgs.makeWrapper ];
    meta.mainProgram = "sakti-host-blood";
  } ''
    mkdir -p "$out/bin" "$out/lib" "$out/libexec" "$out/share/sakti-host-blood"
    install -Dm755 ${hostBloodLibrary}/bin/sakti-host-blood "$out/libexec/sakti-host-blood"
    install -Dm755 ${irohFfi}/lib/libsakti_iroh_ffi.so "$out/lib/libsakti_iroh_ffi.so"
    install -Dm755 ${psychoscriptHelper}/bin/sakti-psychoscript-helper "$out/lib/sakti-psychoscript-helper"
    cp -R ${../apps/host-blood/migrations} "$out/share/sakti-host-blood/migrations"
    makeWrapper "$out/libexec/sakti-host-blood" "$out/bin/sakti-host-blood" \
      --suffix PATH : ${lib.makeBinPath (runtimeTools ++ [ pkgs.bash pkgs.coreutils pkgs.curl ])} \
      --set-default SAKTI_CODEDB_BIN ${codedb}/bin/codedb \
      --set-default SAKTI_IROH_FFI_LIB "$out/lib/libsakti_iroh_ffi.so" \
      --set-default SAKTI_BLOOD_CODEMODE_HELPER "$out/lib/sakti-psychoscript-helper" \
      --set-default SAKTI_BLOOD_MIGRATIONS_DIR "$out/share/sakti-host-blood/migrations" \
      --add-flags "--serve --packaged"
  '';

  nsh = pkgs.stdenvNoCC.mkDerivation {
    pname = "nsh-build-cli";
    version = "0.10.0";
    src = pkgs.fetchurl {
      url = "https://github.com/longbridge/nsh/releases/download/v0.10.0/nsh-linux-x86_64.tar.gz";
      sha256 = "e3cf02629ba3efc781f76a60a29b7a85d89c5fba700dc868f346136f987e7f01";
    };
    dontUnpack = true;
    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [ pkgs.stdenv.cc.cc.lib ];
    installPhase = ''
      mkdir -p "$out/bin"
      tar -xzf "$src" -C "$out" --strip-components=1 nsh/bin/nsh
    '';
  };

  # NSH resolves the generated runner and inspects the extensions separately.
  clientLock = ./client-Cargo.lock;
  vendor = pkgs.symlinkJoin {
    name = "sakti-client-vendor";
    paths = map (lockFile: pkgs.rustPlatform.importCargoLock { inherit lockFile; }) [
      clientLock
      ../apps/client/ext/sakti-composer/Cargo.lock
      ../apps/client/ext/sakti-folder-picker/Cargo.lock
      ../apps/client/ext/sakti-local-terminal/Cargo.lock
    ];
  };
  nshCargo = pkgs.writeShellScript "sakti-release-cargo" ''
    for argument do
      case "$argument" in
        */apps/client/.nsh/rust/Cargo.toml|*/apps/client/.nsh/rust-describe/Cargo.toml)
          lock="''${argument%/*}/Cargo.lock"
          if [ ! -e "$lock" ]; then
            cp ${clientLock} "$lock"
          fi
          exec ${pkgs.cargo}/bin/cargo \
            --config "patch.crates-io.nsh-core.path='${nshCore}'" \
            --config "patch.crates-io.nsh-base.path='${nshBase}'" \
            --config "patch.crates-io.nsh-platform-linux.path='${nshLinux}'" \
            "$@" --locked
          ;;
      esac
    done
    exec ${pkgs.cargo}/bin/cargo "$@"
  '';
  client = pkgs.stdenv.mkDerivation {
    pname = "sakti-client";
    inherit version;
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [ ../apps/client ../contracts ../tests/fixtures ];
    };
    strictDeps = true;
    nativeBuildInputs = with pkgs; [ nsh cargo rustc pkg-config wrapGAppsHook4 ];
    buildInputs = nshRuntimeLibraries ++ (with pkgs; [ zstd aws-lc ]);
    dontWrapGApps = true;
    buildPhase = ''
      runHook preBuild
      export HOME="$TMPDIR/home" CARGO_HOME="$TMPDIR/cargo" CARGO_TARGET_DIR="$TMPDIR/target"
      export CARGO="${nshCargo}" CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS="$NIX_BUILD_CORES"
      mkdir -p "$HOME" "$CARGO_HOME" "$TMPDIR/vendor"
      # QuickJS copies source modes into OUT_DIR before applying its patches.
      # Keep its vendored sources writable for that build script.
      for crate in ${vendor}/*; do
        case "$crate" in
          */quickjs-jit-sys-*)
            cp -rL "$crate" "$TMPDIR/vendor/"
            chmod -R u+w "$TMPDIR/vendor/$(basename "$crate")"
            ;;
          *) ln -s "$crate" "$TMPDIR/vendor/" ;;
        esac
      done
      cat > "$CARGO_HOME/config.toml" <<CONFIG
      [source.crates-io]
      replace-with = "vendor"
      [source.vendor]
      directory = "$TMPDIR/vendor"
      CONFIG
      nsh package apps/client --target linux --app-version ${version} --out package
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out/libexec/sakti"
      cp -r package/Sakti/. "$out/libexec/sakti/"
      runHook postInstall
    '';
    postFixup = ''
      wrapGApp "$out/libexec/sakti/Sakti"
    '';
  };

  launcher = pkgs.writeShellApplication {
    name = "sakti";
    runtimeInputs = with pkgs; [ curl coreutils ];
    text = ''
      host=${lib.getExe host}
      client=${client}/libexec/sakti/Sakti
      ${builtins.readFile ./launch-sakti.sh}
    '';
  };
  sakti = pkgs.runCommand "sakti-${version}" { meta.mainProgram = "sakti"; } ''
    mkdir -p "$out/bin" "$out/share/applications"
    ln -s ${lib.getExe launcher} "$out/bin/sakti"
    ln -s ${lib.getExe host} "$out/bin/sakti-host"
    substitute ${client}/libexec/sakti/dev.sakti.code.desktop \
      "$out/share/applications/dev.sakti.code.desktop" \
      --replace-fail 'Exec=Sakti' "Exec=$out/bin/sakti"
  '';
in
{
  inherit sakti host codedb reylo;
  sakti-host-blood = saktiHostBlood;
}
