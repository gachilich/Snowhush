{
  description = "Snowhush with Umbriel and Noctalia support";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs = { self, nixpkgs }:
    let
      forLinux = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ];
    in {
      packages = forLinux (system: rec {
        snowhush = nixpkgs.legacyPackages.${system}.callPackage ./package.nix { };
        default = snowhush;
      });
      homeManagerModules.default = import ./home-manager.nix self;
      homeManagerModules.snowhush = self.homeManagerModules.default;
    };
}
