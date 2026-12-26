{
  description = "Notes between coding agents that forget themselves";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = {
    self,
    nixpkgs,
  }: let
    inherit (nixpkgs) lib;
    forAllSystems = lib.genAttrs ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
  in {
    packages = forAllSystems (system: let
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      default = pkgs.rustPlatform.buildRustPackage {
        pname = "memo";
        version = self.shortRev or self.dirtyShortRev or "dev";
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [./Cargo.toml ./Cargo.lock ./src ./tests];
        };
        cargoLock.lockFile = ./Cargo.lock;
        # nixpkgs asks for its own sqlite; the bundled one is what the tests are run against
        preBuild = "unset LIBSQLITE3_SYS_USE_PKG_CONFIG";
        nativeCheckInputs = [pkgs.gitMinimal pkgs.hostname];
        meta = {
          description = "Notes between coding agents that forget themselves";
          homepage = "https://github.com/jackboykin/memo";
          license = lib.licenses.mit;
          mainProgram = "memo";
        };
      };
    });

    overlays.default = final: _: {memo = self.packages.${final.stdenv.hostPlatform.system}.default;};

    formatter = forAllSystems (system: nixpkgs.legacyPackages.${system}.alejandra);
  };
}
