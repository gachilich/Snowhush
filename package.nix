{ lib, rustPlatform, fetchurl, pkg-config, wayland, libglvnd, makeWrapper }:
rustPlatform.buildRustPackage {
  pname = "snowhush";
  version = (builtins.fromTOML (builtins.readFile ./linux/Cargo.toml)).package.version;
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [ ./core ./depth ./linux ./net ./locales ./windows/assets ./site/assets/icon-512.png ./LICENSE ];
  };
  sourceRoot = "source/linux";
  cargoLock.lockFile = ./linux/Cargo.lock;
  nativeBuildInputs = [ pkg-config makeWrapper ];
  buildInputs = [ wayland libglvnd ];
  CARGO_PROFILE_RELEASE_LTO = "false";
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16";
  SNOWHUSH_DEPTH_WEIGHTS = fetchurl {
    url = "https://huggingface.co/depth-anything/Depth-Anything-V2-Small/resolve/03876f8651c73a60fe4c2c48294e09fcb6838fcf/depth_anything_v2_vits.pth";
    sha256 = "715fade13be8f229f8a70cc02066f656f2423a59effd0579197bbf57860e1378";
  };
  postInstall = ''
    install -Dm644 packaging/snowhush.desktop $out/share/applications/snowhush.desktop
    install -Dm644 ../site/assets/icon-512.png $out/share/icons/hicolor/512x512/apps/snowhush.png
    install -Dm644 ../LICENSE $out/share/doc/snowhush/LICENSE
    wrapProgram $out/bin/snowhush --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [ libglvnd wayland ]}
  '';
  meta.mainProgram = "snowhush";
}
