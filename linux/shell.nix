{ pkgs ? import <nixpkgs> { } }:
pkgs.mkShell {
  packages = with pkgs; [ cargo rustc rustfmt pkg-config curl wayland libglvnd ];
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [ pkgs.libglvnd pkgs.wayland ];
  CARGO_PROFILE_RELEASE_LTO = "false";
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16";
}
