{
  description = "berlin nixshell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = {
    nixpkgs,
    flake-utils,
    ...
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        pkgs = import nixpkgs {inherit system;};
        llvm = pkgs.lib.getBin pkgs.rustc.llvmPackages.llvm;
        emacsWithOxHugo = pkgs.emacs.pkgs.withPackages (epkgs: [epkgs.ox-hugo]);
        graphicsTex = pkgs.texliveBasic.withPackages (tex: [tex.standalone tex.preview tex.pgf tex.pgfplots tex.dvisvgm tex.amsfonts tex.luatex tex.luaotfload tex.fontspec tex.lm tex.unicode-data tex.luatex85 tex.luatexbase tex.lualibs]);
      in {
        formatter = pkgs.alejandra;

        devShells = rec {
          default = pkgs.mkShell {
            packages = [
              pkgs.rustc
              pkgs.cargo
              pkgs.cargo-llvm-cov
              pkgs.clippy
              pkgs.rust-analyzer
              pkgs.rustfmt
              emacsWithOxHugo
              pkgs.nodejs_24
              pkgs.gitMinimal
              pkgs.jq
              pkgs.nil
            ];
            RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
            LLVM_COV = "${llvm}/bin/llvm-cov";
            LLVM_PROFDATA = "${llvm}/bin/llvm-profdata";
          };

          # Author-time TikZ compilation is deliberately absent from the build shell.
          diagrams = pkgs.mkShell {
            packages = [
              emacsWithOxHugo
              graphicsTex
              pkgs.poppler-utils
            ];
          };

          # Optional, explicitly authorized paper compilation and vector figures.
          papers = pkgs.mkShell {
            packages = [graphicsTex pkgs.pandoc pkgs.poppler-utils pkgs.rustc pkgs.cargo];
          };

          quality = pkgs.mkShell {
            inputsFrom = [default papers];
            inherit (default) LLVM_COV LLVM_PROFDATA;
          };
        };
      }
    );
}
