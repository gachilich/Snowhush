# Install the release executable built in shell.nix, retaining its runtime libraries.
{ pkgs ? import <nixpkgs> { } }:
let
  libs = pkgs.lib.makeLibraryPath [
    pkgs.wayland
    pkgs.libglvnd
    pkgs.stdenv.cc.cc.lib
    pkgs.glibc
  ];
in
pkgs.runCommand "snowhush-umbriel" { nativeBuildInputs = [ pkgs.patchelf ]; } ''
  install -Dm755 ${./target/release/snowhush} "$out/bin/snowhush"
  patchelf --set-interpreter "$(cat ${pkgs.stdenv.cc}/nix-support/dynamic-linker)" \
    --set-rpath "${libs}" "$out/bin/snowhush"
''
