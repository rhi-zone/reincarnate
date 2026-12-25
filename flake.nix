{
  description = "reincarnate - legacy software lifting framework";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
      in
      {
        devShells.default = pkgs.mkShell rec {
          buildInputs = with pkgs; [
            stdenv.cc.cc
            # Rust toolchain
            rustc
            cargo
            rust-analyzer
            clippy
            rustfmt
            # Fast linker for incremental builds
            mold
            clang
            # JS tooling for docs
            bun
            # Runtime for the parsers generated from the Kaitai Struct specs
            (python3.withPackages (ps: [ ps.kaitaistruct ]))
          ];
          LD_LIBRARY_PATH = "${pkgs.lib.makeLibraryPath buildInputs}:$LD_LIBRARY_PATH";
        };

        # Regenerates the Kaitai Struct parsers. Separate from the default shell
        # because the compiler pulls in a JDK (about 400 MiB to download).
        devShells.kaitai = pkgs.mkShell {
          packages = [ pkgs.kaitai-struct-compiler ];
        };
      }
    );
}
