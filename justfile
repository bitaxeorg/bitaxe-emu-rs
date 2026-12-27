# The emulator's tasks; `just` lists them. Run them in the flake's shell (`direnv allow`, or
# `nix develop -c just <task>`).

# The esp-miner-rs checkout whose firmware `firmware` and `emu` build.
esp_miner_rs := "../esp-miner-rs"

default:
    @just --list

# Build the emulator
build:
    cargo build --release

# The emulator in its window, its arguments after (`just run --board 601`)
run *args:
    cargo run --release -- {{ args }}

# Built in esp-miner-rs's own flake, with the emulator's Wi-Fi as its default.
# esp-miner-rs's firmware for a board feature (`nerdaxe-gamma`) into target/firmware
firmware board:
    #!/usr/bin/env bash
    set -euo pipefail
    out="$PWD/target/firmware"
    mkdir -p "$out"
    cd "{{ esp_miner_rs }}/firmware"
    WIFI_SSID=bitaxe-emu WIFI_PASSWORD=bitaxe-emu nix develop .. -c bash -c \
        "cargo build --release --features={{ board }} && espflash save-image --chip esp32s3 --merge \
        --flash-size 16mb --partition-table partitions.csv \
        target/xtensa-esp32s3-none-elf/release/esp-miner-rs $out/esp-miner-rs-{{ board }}.bin"
    cp target/xtensa-esp32s3-none-elf/release/esp-miner-rs "$out/esp-miner-rs-{{ board }}.elf"

# A board running esp-miner-rs from its checkout, emulator arguments after (`just emu bitaxe-601 --headless 60`)
emu board *args: (firmware board)
    cargo run --release -- --flash target/firmware/esp-miner-rs-{{ board }}.bin \
        --elf target/firmware/esp-miner-rs-{{ board }}.elf {{ args }}

# The tests
test:
    cargo test --release

# The emulator's crate only: `cargo fmt --all` would reformat the path dependencies too.
# Formatting and lints, as checked before a commit
check:
    cargo fmt -p bitaxe-emu-rs -- --check
    cargo clippy --release -p bitaxe-emu-rs --all-targets -- -D warnings

# Format the emulator's crate
fmt:
    cargo fmt -p bitaxe-emu-rs

# The board pictures from their KiCad projects in ../hardware (`just render nerdaxe-gamma`, all without a name)
render *boards:
    assets/render-boards.sh "" {{ boards }}

# The Nix package (`result/bin/bitaxe-emu`)
package:
    nix build

# The build outputs: target/ (with the firmware of `firmware`) and the Nix package's `result` link
clean:
    cargo clean
    rm -f result
