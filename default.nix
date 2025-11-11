{ lib
, rustPlatform
, fetchFromGitHub
, pkg-config
, stdenv
, darwin
, makeWrapper
, getent
, procps
, coreutils
, findutils
, openssl
}:

rustPlatform.buildRustPackage rec {
  pname = "nix-top";
  version = "0.4.0";

  src = ./.;

  cargoLock = {
    lockFile = ./Cargo.lock;
  };

  nativeBuildInputs = [ pkg-config makeWrapper ];

  buildInputs = [ openssl ] ++ lib.optionals stdenv.isDarwin [
    darwin.apple_sdk.frameworks.IOKit
    darwin.apple_sdk.frameworks.CoreServices
    darwin.apple_sdk.frameworks.Security
  ];

  postInstall = ''
    # Wrap the binary to ensure runtime dependencies are available
    wrapProgram $out/bin/nix-top \
      --prefix PATH : ${lib.makeBinPath [
        getent
        procps
        coreutils
        findutils
      ]}
  '';

  meta = with lib; {
    description = "Tracks what nix is building in real-time with a modern TUI interface";
    homepage = "https://github.com/samueldr/nix-top";
    license = licenses.mit;
    maintainers = with maintainers; [ samueldr ];
    platforms = platforms.linux ++ platforms.darwin;
    mainProgram = "nix-top";
  };
}