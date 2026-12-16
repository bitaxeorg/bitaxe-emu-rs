{
  lib,
  makeRustPlatform,
  rust-bin,
  copyDesktopItems,
  makeDesktopItem,
  pkg-config,
  removeReferencesTo,
  zstd,
  dejavu_fonts,
  wayland,
  libxkbcommon,
  vulkan-loader,
  # rax source tree, for the Xtensa LX7 core.
  rax,
  # esp32s3-rax source tree, the ESP32-S3 on rax.
  esp32s3-rax,
  # ESP32-S3 internal ROM image, the default of `--rom`.
  rom,
}:

let
  # The toolchain of rust-toolchain.toml, without the development components.
  rust = rust-bin.fromRustupToolchain {
    inherit ((lib.importTOML ../rust-toolchain.toml).toolchain) channel;
    profile = "minimal";
  };
  rustPlatform = makeRustPlatform {
    cargo = rust;
    rustc = rust;
  };
  # Libraries the BLIT desktop backend opens at run time.
  runtimeLibs = [
    wayland
    libxkbcommon
    vulkan-loader
  ];
  fonts = "${dejavu_fonts}/share/fonts/truetype";
  # Cargo.lock with esp32s3-rax and rax (and vm-memory, a path dependency
  # inside rax) as path packages: the package builds esp32s3-rax from the tree
  # of `esp32s3-rax` and rax from the sparse tree of `rax`, not from rax's git
  # repository, whose documents take 3 GB.
  gitSources = [
    ''source = "git+https://github.com/Georges760/rax''
    ''source = "git+https://github.com/GPTechinno/esp32s3-rax''
  ];
  lockFileContents = lib.concatStringsSep "\n" (
    lib.filter (line: !lib.any (source: lib.hasPrefix source line) gitSources) (
      lib.splitString "\n" (builtins.readFile ../Cargo.lock)
    )
  );
in
rustPlatform.buildRustPackage {
  pname = "bitaxe-emu";
  inherit ((lib.importTOML ../Cargo.toml).package) version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../src
      (lib.fileset.fileFilter (file: file.hasExt "png") ../assets)
      ../assets/esp32s3-bootloader.bin
      ../artifacts/block-756951.json
    ];
  };

  cargoLock = {
    inherit lockFileContents;
    outputHashes = {
      # the router of esp32s3-rax's network, which it takes by git
      "emu-net-0.1.0" = "sha256-sBAvPylHhK4hHEuSKkMS7pM+y84d3fiE172QETg/eaU=";
      # the TMP1075 and EMC230x device models, from the `model` branches of their forks
      "emc230x-0.8.0" = "sha256-27ium585cO7rY0P51S4/XKnKq1qTmLdnk84SQaeqPsQ=";
      "tmp1075-0.2.0" = "sha256-j3k1dQwH+A4c9VisyYY0/u44a70wnOLedr2GhuEx4fk=";
      # the DS4432 device model, on `master`, not released yet
      "ds4432-0.3.1" = "sha256-8sBlnleyX4nWmtCoDPrI4WvDD87Yw3Jd3Fzi1Q7sz2k=";
    };
  };

  # esp32s3-rax, which the manifest takes by git (by path from the workspace's
  # `emulator` directory up to bd32d2c): a copy of the `esp32s3-rax` tree in
  # the source, at the revision the lock names, pointing to the rax tree. Its
  # manifest names rax by path, `../upstream/rax` up to a432e4b and
  # `../../upstream/rax` after, then by git, the fork's `feat/xtensa-esp32s3`
  # branch, then a commit of it (`rev`, since 2129edb). The Cargo.lock of the vendored dependencies replaces the source's,
  # as cargo's checks need.
  postPatch = ''
    cp -r ${esp32s3-rax} esp32s3-rax
    chmod -R u+w esp32s3-rax
    sed -i -E \
      -e 's#"(\.\./)+upstream/rax"#"${rax}"#' \
      -e 's#git = "https://github.com/Georges760/rax", (branch|rev) = "[^"]*"#path = "${rax}"#' \
      esp32s3-rax/Cargo.toml
    grep -q 'path = "${rax}"' esp32s3-rax/Cargo.toml
    sed -i -E \
      -e 's#"\.\./emulator/esp32s3-rax"#"./esp32s3-rax"#' \
      -e 's#git = "https://github.com/GPTechinno/esp32s3-rax", branch = "[^"]*"#path = "./esp32s3-rax"#' \
      Cargo.toml
    grep -q 'path = "./esp32s3-rax"' Cargo.toml
    cp ${builtins.toFile "Cargo.lock" lockFileContents} Cargo.lock
  '';

  nativeBuildInputs = [
    copyDesktopItems
    pkg-config
    removeReferencesTo
  ];
  buildInputs = [ zstd ];

  # Both binaries: bitaxe-emu and esp32s3-run (of esp32s3-rax).
  cargoBuildFlags = [
    "-p"
    "bitaxe-emu-rs"
    "-p"
    "esp32s3-rax"
  ];
  cargoTestFlags = [
    "-p"
    "bitaxe-emu-rs"
    "-p"
    "esp32s3-rax"
  ];

  env = {
    BITAXE_EMU_FONT = "${fonts}/DejaVuSans.ttf";
    BITAXE_EMU_FONT_MONO = "${fonts}/DejaVuSansMono.ttf";
    ESP32S3_ROM = "${rom}";
  };

  # The launcher entry; its window has the title "Bitaxe emulator".
  desktopItems = [
    (makeDesktopItem {
      name = "bitaxe-emu";
      desktopName = "Bitaxe Emulator";
      genericName = "Bitaxe board emulator";
      comment = "Run Bitaxe miner firmware on an emulated board";
      exec = "bitaxe-emu";
      icon = "bitaxe-emu";
      categories = [
        "Development"
        "Emulator"
      ];
      keywords = [
        "bitaxe"
        "bitcoin"
        "esp32"
        "miner"
      ];
    })
  ];

  postInstall = ''
    install -Dm644 ${../assets/bitaxe-emu.svg} $out/share/icons/hicolor/scalable/apps/bitaxe-emu.svg
  '';

  # The rax source paths left in panic messages are not a run-time dependency.
  # The RPATH is extended after the fixup, which drops the entries no DT_NEEDED
  # uses.
  postFixup = ''
    remove-references-to -t ${rax} -t ${esp32s3-rax} $out/bin/*
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/bitaxe-emu
  '';

  meta = {
    description = "Bitaxe emulator: the ESP32-S3 runs the miner firmware with the board around it";
    homepage = "https://github.com/bitaxeorg/bitaxe-emu-rs";
    license = lib.licenses.gpl3Plus;
    mainProgram = "bitaxe-emu";
    platforms = lib.platforms.linux;
  };
}
