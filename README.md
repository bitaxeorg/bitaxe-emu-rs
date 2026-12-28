# bitaxe-emu-rs

A Bitaxe emulator. The ESP32-S3 of the board runs the miner firmware, and the
rest of the board is modelled around it. A window shows the front of the board
with its display, buttons and fans, next to the board telemetry and the firmware
logs.

![The GammaHex running esp-miner-rs](docs/screenshots/gammahex.png)

| Board menu | Firmware menu |
|---|---|
| ![The board menu](docs/screenshots/board-menu.png) | ![The firmware menu](docs/screenshots/firmware-menu.png) |

Two crates:

- [`esp32s3-rax`](https://github.com/GPTechinno/esp32s3-rax), a repository of
  its own, taken by git from its `main` branch: the ESP32-S3. Its
  processor is [rax](https://github.com/Georges760/rax/tree/feat/xtensa-esp32s3)'s
  Xtensa LX7 interpreter; the crate models the memory map, the boot from the
  internal ROM, the peripherals and a Wi-Fi network around the chip, and has a
  headless runner, `esp32s3-run`. Nothing in it is specific to the Bitaxe.
- `bitaxe-emu` (this crate): the boards around the chip and the window.

## Boards

Every board number the [esp-miner-rs](https://github.com/bitaxeorg/esp-miner-rs)
firmware builds for, and the NerdAxe and NerdQAxe boards, which have no number: they go by name
(`--board nerdaxe-gamma`), with the revision printed on the board modelled:

| Board | Number, or name and revision | Chips | Core regulator | Fans and temperatures | Display |
|---|---|---|---|---|---|
| Max | 102 | 1 × BM1397 | TPS40305 + DS4432 DAC, INA260, VCore on ADC | EMC2101-R, chip diode | OLED |
| Ultra | 201, 202, 205 | 1 × BM1366 | TPS40305 + DS4432 DAC, INA260, VCore on ADC | EMC2101-R, internal sensor | OLED |
| Ultra | 204 | 1 × BM1366 | TPS40305 + DS4432 DAC, INA260, VCore on ADC, the DC jack sensed on GPIO12 (a plug kept in) | EMC2101-R, internal sensor | OLED |
| Ultra | 207 | 1 × BM1366 | TPS546D24A | EMC2101-R, a transistor by the chip | OLED |
| Hex | 302, 303 | 6 × BM1366, 3 domains | TPS546D24A, 12 V | EMC2302 (2 fans), 2 × TMP1075 | OLED |
| Supra | 400, 401 | 1 × BM1368 | TPS40305 + DS4432 DAC, INA260, VCore on ADC | EMC2101-R, internal sensor | OLED |
| Supra | 402, 403 | 1 × BM1368 | TPS546D24A | EMC2101-R, chip diode | OLED |
| Gamma | 600 to 603 | 1 × BM1370 | TPS546D24A | EMC2101-R, chip diode | OLED |
| GammaDuo | 650 | 2 × BM1370 | TPS546D24A | EMC2101-R, chip diode | OLED |
| SupraHex | 701, 702 | 6 × BM1368, 3 domains | TPS546D24A, 12 V | EMC2302 (2 fans), 2 × TMP1075N | OLED |
| GammaTurbo | 801 | 2 × BM1370 | TPS546D24A, 12 V, 2 phases | EMC2103, 2 chip diodes | OLED |
| NajaDuo | 1201 | 2 × BM1373, 2 domains | TPS546D24A, 12 V, 2 phases, chip power enable | EMC2103, 2 chip diodes | ST7789 LCD |
| GammaHex | 1300 | 6 × BM1370, 2 domains | TPS546D24A, 12 V, 4 phases, chip power enable | EMC2103, 2 chip diodes | ST7789 LCD |
| NerdAxe | `nerdaxe`, rev 1.0.2 | 1 × BM1366 | TPS40305 + DS4432 DAC, INA260, VCore on ADC | EMC2101-R, internal sensor | ST7789 LCD (T-Display-S3) |
| NerdAxe Gamma | `nerdaxe-gamma`, rev 2.3 | 1 × BM1370 | TPS546D24A | EMC2101-R, chip diode | ST7789 LCD (T-Display-S3) |
| NerdAxe Gaia | `nerdaxe-gaia`, rev 1.2 | 1 × BM1373 | TPS546D24A, 12 V, chip LDO enable (GPIO12) | EMC2101-R, chip diode | ST7789 LCD (T-Display-S3) |
| NerdQAxe+ | `nerdqaxe-plus`, rev 5.0 | 4 × BM1368 | TPS53647, 12 V, 2 phases, chip LDO enable (GPIO13) | EMC2302 (2 fans), 2 × TMP1075N | ST7789 LCD (T-Display-S3) |
| NerdQAxe++ | `nerdqaxe-plus-plus`, rev 5.1.2 | 4 × BM1370 | TPS53647, 12 V, 3 phases, chip LDO enable (GPIO13) | EMC2302 (2 fans), 2 × TMP1075N | ST7789 LCD (T-Display-S3) |

`--board nerdqaxe-plus-plus-rev7` is the NerdQAxe++ of revision 7, which has a TPS546D24A (0x24, enabled by GPIO10)
in place of the TPS53647: its strap pins are not known, taken as open.

The models:

| Part | Model |
|---|---|
| ESP32-S3 | `esp32s3-rax`: boots from its internal ROM through the 2nd-stage bootloader to the application, from the flash image |
| SSD1306 0.91" OLED, 128×32 (I2C 0x3C) | display RAM, addressing modes, remap, scan direction, start line, offset, invert |
| ST7789 1.9" LCD, 320×170 (8-bit parallel bus on LCD_CAM, with DMA) | frame memory, address window, MADCTL access order, RGB565 byte order, inversion, sleep and display on/off; reset, panel power and backlight lines |
| TPS546D24A (PMBus 0x24) | the `tps546` crate's device model: operating memory and user store, PEC, status registers and SMBALERT#, each command's valid data; each board's strap pins (VSEL: the start-up voltage and its window, 1.2 V on the Gamma, Supra, Ultra 207 and NerdAxe boards, 3.4 V on the Hex boards, 1.15 V on the GammaTurbo, 1.0 V with VSEL open on the NajaDuo and GammaHex; MSEL2: the stack and the overcurrent limits), so that a new device starts on its own as EN/UVLO rises with the input, as on the boards; on the NajaDuo and GammaHex EN/UVLO is the chips' power enable (GPIO10); the start and stop ramps, the output window, the faults and their responses, the telemetry of the input, output, load and regulator temperature |
| TPS53647 (PMBus 0x71) | the `tps53647` crate's device model in NVM mode, with each board's phases: commands with their valid data, PEC, NVM, status registers; ENABLE on GPIO10, VR_RDY on GPIO11; the soft start to VBOOT and the ramps, the protections, the telemetry of the input, output, load and power stage temperature; it does not answer without the board's input |
| TPS40305 + DS4432 (0x48) + INA260 (0x40) | the output voltage from the DAC current into the feedback divider, PWR_EN on GPIO10; the DS4432 is the `ds4432` crate's device model: its two output registers, zero at power-up, and the current OUT0 sources or sinks for the board's RFS (80 kΩ or 80.6 kΩ); the output voltage on ADC1 (GPIO2); the INA260 is the `ina260` crate's device model: the input's voltage and current converted at the configured conversion times and averaging, continuous or triggered, the power, the flags and the alert function (its ALERT pin unconnected on every board) |
| EMC2103-2 (0x2E) | the `emc2103` crate's device model: registers with their power-up values, write masks, read-clear statuses and locks, the SHDN_SEL strap of each board (TRIP_SET open: 65 °C), conversions and limits, the fan driver in its PWM, RPM (FSC) and look-up table modes with spin-up, stall and the 4 s watchdog; the internal sensor at the board temperature, the two chip diodes on External Diodes 1 and 2, nothing on External Diode 3 |
| EMC2101-R (0x4C) | the `emc2101` crate's device model: registers with their power-up values, write masks and read interlocks, conversions, filter and limits, the fan's tachometer on ALERT/TACH, the PWM output with its base clock, PWM_F and polarity, the spin-up routine; each board's ALERT/TACH pull-up (5.6 kΩ, the fan at full drive until the firmware drives it; 10 kΩ on the Max, the fan stopped); the internal sensor next to the chip or at the board temperature, the chip's diode on DP and DN, left open on the boards read through the internal sensor |
| EMC2302 (0x2F, 0x2E on the NerdQAxe boards) | the `emc230x` crate's device model: registers with their power-up values, write masks, read-clear statuses and lock, the register pointer moving on through block reads and writes; each fan driver in its direct setting mode (with or without ramp rate control) or under the RPM-based fan speed control algorithm, the spin-up routine, stall, spin-up and drive fail detection, the 4 s watchdog; the tachometers from the fans' speeds (ALERT unconnected) |
| TMP1075 (0x4A, 0x4B; 0x48, 0x49 on the NerdQAxe boards) | the `tmp1075` crate's device model, the TMP1075 on the Hex and the TMP1075N on the SupraHex and the NerdQAxe boards: the temperature converted at the configured rate or once in shutdown, the limits, ALERT in comparator or interrupt mode (its pin unconnected on every board); each sensor below the warmest chip of its half of the board, or on the NerdQAxe boards one below the warmest chip and one below the power stages |
| BM13xx chain on UART1, NRST on GPIO1 | the `bm13xx-model` crate's chain with its chip crate's model of the board's ASIC (`bm1397`, `bm1366`, `bm1368`, `bm1370`, and `bm1372` for the BM1373): CHIP_ID enumeration, addresses along the chain, registers and core registers with their reset values and write masks, the serial rate the chips' registers set (bytes the ESP32-S3 sends at another rate are lost), PLLs, version rolling, jobs (header or midstate); nonces searched on the host within a small hash budget, each in its chip's nonce layout, or a solved block's nonce returned once the chips' sweep reaches it (`--artifact`); hash counters (each domain, total) at the rate of the cores' hash clocks while the chips have work; the die temperature from the board's heat, and on the BM1370 the supply ADC's four channels from the core voltage |
| Power and heat | chip power from voltage (per domain), frequency and activity; heatsinks with a fan-dependent thermal resistance; regulator and board temperatures; input power |
| BOOT and RESET buttons | GPIO0 and chip enable, clickable on the board picture |

## Running

Start `bitaxe-emu` without arguments, from a terminal or from the desktop's
application menu (the Nix package installs a launcher). The window opens on the
board and firmware chosen last, the Gamma 601 with the latest esp-miner-rs CI
build at first, and its menus change everything while it runs:

| Menu | Choices |
|---|---|
| The board name | every board number, by family; the chip restarts on the new board |
| The firmware | the newest esp-miner-rs CI build for the board, or the newest ESP-Miner CI factory image, each of a branch; the board's factory image of an ESP-Miner release (the newest by default), which holds the board settings and needs no token; or a flash image file, with the ELF of the application for its defmt logs (by default the image's path with `.elf`) |
| Settings | the ESP32-S3 ROM image and the MAC address (the chip restarts with them); whether the flash is written back to its file when the emulator stops; saving the display's image as PNG |

Click RESET to restart the chip. BOOT is held as long as the mouse button is.
The choices are kept in `~/.config/bitaxe-emu/choice`.

### CI builds

The emulator looks up the newest run of the firmware's CI on the branch that
holds the build (`esp-miner-rs-<board>` for esp-miner-rs, such as
`esp-miner-rs-bitaxe-601`, or `untested-esp-miner-rs-<board>` while the board
has not run it on hardware; `esp-miner-factory.bin` for ESP-Miner), downloads
it once into `~/.cache/bitaxe-emu`, and uses the cache when GitHub cannot be
reached. GitHub serves CI artifacts to authenticated
clients only: the token comes from `GH_TOKEN`, `GITHUB_TOKEN`, or the GitHub CLI
(`gh auth login`).

The esp-miner-rs CI keeps the application image and its ELF. The emulator adds
the ESP32-S3 2nd-stage bootloader (`assets/esp32s3-bootloader.bin`, the one
`espflash save-image --merge --flash-size 16mb` writes) and the partition table
of the run's `firmware/partitions.csv` to make the flash.

An ESP-Miner release brings a factory image per board (`esp-miner-factory-<board>-<tag>.bin`,
with the board settings in NVS); it is downloaded the same way, without a token.

### Options

Every option has an environment variable, and the window's menus change them
while it runs (except the run modes, `--headless` and `--display-png` after it).
An option or its variable overrides the choice kept from the window.

| Option | Variable | Window |
|---|---|---|
| `--board <number or family>` (`601`, `gamma`...; by default the number in the flash or ELF file name, `...bitaxe-601...`) | `BITAXE_EMU_BOARD` | board menu |
| `--flash <image>` (bootloader, partition table and application, `espflash save-image --merge`) | `BITAXE_EMU_FLASH` | firmware menu, Flash image |
| `--elf <file>` | `BITAXE_EMU_ELF` | firmware menu, ELF |
| `--firmware esp-miner-rs\|esp-miner\|esp-miner-release` (the newest CI build, or an ESP-Miner release) | `BITAXE_EMU_FIRMWARE` | firmware menu |
| `--branch <name>` (`main` for esp-miner-rs, `master` for ESP-Miner; for a release, its tag, `latest` by default) | `BITAXE_EMU_BRANCH` | firmware menu, branch or version |
| `--rom <file>` (by default the image of the build: `ESP32S3_ROM` at build time, which the flake's package and development shell set to the image `nix/rom.nix` fetches) | `BITAXE_EMU_ROM` | Settings |
| `--mac <address>` (default `7c:df:a1:0b:17:ae`) | `BITAXE_EMU_MAC` | Settings |
| `--wifi-ssid <name>` (the access point the chip can join, default `bitaxe-emu`) | `BITAXE_EMU_WIFI_SSID` | — |
| `--wifi-pass <passphrase>` (its WPA2-Personal passphrase, 8 to 63 characters, default `bitaxe-emu`; empty for an open network) | `BITAXE_EMU_WIFI_PASS` | — |
| `--http-port <port>` (host port forwarded to the chip's web server, default 8080, 0 for none) | `BITAXE_EMU_HTTP_PORT` | — |
| `--no-wifi` (no network around the chip) | `BITAXE_EMU_NO_WIFI` | — |
| `--skip-self-test` (clear ESP-Miner's factory self-test flag, `selftest` in the NVS of the flash, before boot) | `BITAXE_EMU_SKIP_SELF_TEST` | — |
| `--nvs <file>` (an NVS partition image, a backup read from a board or one made by ESP-IDF's `nvs_partition_gen`, written in place of the flash's before boot, the rest of the partition erased; kept in the flash file with `--persist`) | `BITAXE_EMU_NVS` | — |
| `--nvs-dump [prefix]` (after a headless run, print the NVS items as the firmware reads them, `nvs namespace:key = value`, those whose key or `namespace:key` starts with the prefix, all of them without one; `--headless 0` prints those of the flash image without running it) | `BITAXE_EMU_NVS_DUMP` | — |
| `--pool <host[:port]>` (a Stratum V1 pool written into the NVS settings before boot, as ESP-Miner's `pool_N` objects, read since v2.15.0 and by esp-miner-rs, and its older `stratum*` keys, with the emulated access point as the Wi-Fi settings; port 3333 by default; `127.0.0.1`/`localhost` mean this host, seen from the chip as 10.0.2.2) | `BITAXE_EMU_POOL` | — |
| `--pool-user <name>` (worker name for `--pool`, default `bitaxe-emu`) | `BITAXE_EMU_POOL_USER` | — |
| `--pool-pass <password>` (password for `--pool`, default `x`) | `BITAXE_EMU_POOL_PASS` | — |
| `--artifact <file>` (an ArtifactPool block artifact, JSON, checked when loaded: the chips return its nonce when they get its work, from a pool serving it) | `BITAXE_EMU_ARTIFACT` | — |
| `--artifact-pool [addr]` (serve `--artifact`, or block 756951 built in, from a Stratum V1 pool inside the emulator, on `127.0.0.1:0` by default; without `--pool`, the firmware's pool settings name it) | `BITAXE_EMU_ARTIFACT_POOL` | — |
| `--wifi-trace` (log every Wi-Fi frame, with the ARP, IPv4, UDP and TCP headers of the data frames) | `BITAXE_EMU_WIFI_TRACE` | — |
| `--persist [true\|false]` (write the flash back to its file when the emulator stops, keeping the settings the firmware saved) | `BITAXE_EMU_PERSIST` | Settings |
| `--display-png <file>` (where to save the display's image) | `BITAXE_EMU_DISPLAY_PNG` | Settings, Save as PNG |
| `--headless <seconds>` (run without a window, print the logs and the OLED as text) | `BITAXE_EMU_HEADLESS` | — |

```bash
# A local build of esp-miner-rs, headless for 10 s:
espflash save-image --chip esp32s3 --merge --flash-size 16mb \
  --partition-table partitions.csv esp-miner-rs esp-miner-rs-bitaxe-601.bin
bitaxe-emu --flash esp-miner-rs-bitaxe-601.bin --elf esp-miner-rs --headless 10
# The newest esp-miner-rs CI build for the GammaHex:
BITAXE_EMU_FIRMWARE=esp-miner-rs BITAXE_EMU_BOARD=1300 bitaxe-emu
# Mining on a Stratum V1 pool listening on this machine, headless for 30 s:
bitaxe-emu --board 601 --firmware esp-miner-release \
  --pool 127.0.0.1:3333 --pool-user bitaxe-01 --skip-self-test --headless 30
```

`--pool` writes the pool, and the emulated access point's name and passphrase
as the Wi-Fi settings, into the flash's NVS before boot, in both pool formats:
the `pool_1` and `pool_2` objects with their indices, which ESP-Miner reads
since v2.15.0 and esp-miner-rs too, and the `stratum*` and `fbstratum*` keys of
the earlier releases, primary and fallback both set to it. It marks the items
it replaces erased and opens a new NVS page when the active one fills, always
leaving a page free as ESP-IDF requires; a partition too full for them is left
as it was. The host is the one the chip sees: `127.0.0.1` and `localhost`
become 10.0.2.2, the host through the emulated router; with `--persist` on a
flash file the settings are kept in that file, as with `--skip-self-test`. The
pool's difficulty still decides how rarely a nonce is found (see Limits): the
connection, authorization, version rolling and work are the pool's, the
hashing stays the host's.

### Replaying a solved block

[ArtifactPool](https://github.com/256foundation/ArtifactPool) serves solved
mainnet blocks as mining jobs and reports a rediscovery when a miner submits
the historical header. Given the same block artifact, `--artifact <file>`, the
emulated chips return the block's nonce, with its version bits, as soon as they
get its work (the same previous block, merkle root, time and bits, so the first
extranonce2 of its coinbase), where the host's search would never find it: the
whole mining loop runs at the pool's real difficulty, from the job to the
submitted share. A chip returns it only where its own search would reach it:
the nonce must fall in a chip's share of the nonces (the BM1397 puts its
address in bits 21:14 of its nonces, so block 756951's is out of reach of a
single chip at address 0) and within what a core sweeps between version rolls
(with ESP-Miner 2.15.4's hash counting number, a BM1373 at 327 MHz sweeps the
first fifth of each core's nonces, and 756951's lies beyond).
Each job with that work returns it, so a firmware that sends the same work in
two jobs submits it twice, the second share a duplicate. `--artifact-pool` runs such a pool inside the emulator, on a
thread of the host, serving `--artifact` or block 756951, the mainnet block with
the lowest hash, built in, at difficulty 256 with version bits 13 to 15 to
roll (ArtifactPool's settings for the Gamma 601); without `--pool`, the
firmware's settings name it.

```bash
# The pool inside the emulator, block 756951:
bitaxe-emu --board 601 --firmware esp-miner-release --artifact-pool \
  --skip-self-test --headless 30
# artifact pool: bitaxe-emu found block 756951 again, 0000000000000000000000005d6f06154c8685146aa7bc3dc9843876c9cefd0f (share difficulty 5.0542e19)
# ArtifactPool itself serving block 845123, in another terminal:
artifact-pool --artifact artifacts/block-845123.json --version-mask 0000e000
bitaxe-emu --board 601 --firmware esp-miner-release --pool 127.0.0.1:3333 \
  --artifact path/to/ArtifactPool/artifacts/block-845123.json --skip-self-test --headless 30
```

The chips "find" the nonce because it is known: it is not hashing, and any
other share stays the host's search (see Limits).

### Wi-Fi

The chip's Wi-Fi MAC is emulated (`esp32s3-rax/docs/wifi-mac.md`; the radio is
not: every frame arrives at -40 dBm on channel 1), and the emulator surrounds it
with a small network, in pure Rust:

- an access point, `bitaxe-emu` (`--wifi-ssid`), WPA2-Personal with the
  passphrase `bitaxe-emu` (`--wifi-pass`; empty for an open network), that
  answers scans, runs the 4-way handshake and lets the chip's station join
  (its frames are CCMP-protected, which the chip's MAC does in hardware);
  behind it a router (smoltcp) gives the chip
  10.0.2.15/24 by DHCP (gateway and DNS 10.0.2.2), forwards its DNS queries to
  the host's resolver and carries its UDP and TCP connections out through the
  host's sockets (NAT; 10.0.2.2 itself means the host). The firmware reaches its
  pool this way;
- a station that joins the chip's own access point (the open setup network of
  AxeOS and esp-miner-rs) and takes an address from it;
- `http://localhost:8080/` (`--http-port`) reaches the chip's web server through
  whichever is connected: the router once the chip has joined `bitaxe-emu`,
  else the station on the chip's setup network. A firmware without Wi-Fi
  settings is thus configured from the host: enter `bitaxe-emu` and the
  password `bitaxe-emu` on its setup page, save, restart. A firmware set up for
  an open network does not try the default one: give it the password, or run
  the emulator with `--wifi-pass ""`.

The host's sockets run in real time: the window paces the emulation to the wall
clock, and `BITAXE_EMU_REALTIME=1` does the same for a headless run. The
beacons of the chip's own access point are not emulated (its clients find it by
probing).

Debugging aids, all optional: `BITAXE_EMU_HASH_BUDGET=<hashes>` sets the hashes
the host computes for the chips per update of the chain (2000 by default; a
larger budget finds more nonces and slows the run), `BITAXE_EMU_SCRIPT="2.0:boot_down,4.6:boot_up,6:reset"`
presses buttons at given times in headless runs (`input_off` and `input_on` cut the board's input and
give it back, the ESP32-S3 staying powered as by its USB port: `"0:input_off"` starts a board
without it), `BITAXE_EMU_MMIO_LOG=1` prints
the last peripheral accesses, `BITAXE_EMU_PROFILE=1` samples the call chains,
`ESP32S3_I2C_TRACE=1` traces the I2C command lists,
`BITAXE_EMU_I2C_DEAF="0x4c:2"` makes the board's I2C part at that address leave
its first addressings unacknowledged (two here, every one without a count), as a
part a reset left deaf for a moment or an absent one,
`BITAXE_EMU_I2C_LOG=0x71` logs the bytes written to the I2C part at that address, a line for each
transfer (`0x71:all` for those that read too, the bytes read after `->`),
`BITAXE_EMU_DUMP="0x40370000:0x70000:iram.bin,..."` saves memory ranges at the
end of a headless run, and `BITAXE_EMU_CONSOLE_DUMP=<prefix>` appends the raw
UART0 and USB-Serial-JTAG output to `<prefix>.uart` and `<prefix>.usb`.
`BITAXE_EMU_MMIO_LOG` also gives the PC of each access. Memory corruption and
stack overflows: `BITAXE_EMU_WATCH="0x3fcd4b08:4"` logs every write the cores
make to a range, with the PC, stack pointer and call chain;
`BITAXE_EMU_STACK_WATCH="0x3fc88000:0x3fcdb700"` reports the deepest function
frame of PRO_CPU in a stack range (checked at each `ENTRY`), with its call
chain; `BITAXE_EMU_BREAK="0x4037c232,..."` records the time, registers and call
chain of the cores at given addresses (the first 16 times, from
`BITAXE_EMU_BREAK_FROM` seconds if set); `BITAXE_EMU_WIFI_STATS=1`
logs the Wi-Fi MAC counters every second. Those three run the cores one
instruction at a time, as does the MMIO log. The headless report ends with the
interrupt sources routed to PRO_CPU (`source>line`, `!` when raised).

### Building

The development environment is the flake (the stable Rust of
`rust-toolchain.toml`, the Wayland libraries, the fonts, the ESP32-S3 ROM image and `espflash`): `direnv allow` (the local `.envrc` holds `use flake`), or prefix
commands with `nix develop -c`. Then `cargo build --release` builds
`target/release/bitaxe-emu`.

The `justfile` holds the usual tasks (`just` lists them): `build`, `run`, `test`, `check` (format
and lints), `fmt`, `render` (the board pictures), `package` (`nix build`), `clean`, and
`just emu <board feature> [arguments]`, which builds esp-miner-rs's firmware for that board from
its checkout next to this one (`../esp-miner-rs`, in its own flake, the emulator's Wi-Fi as its
default) and runs it: `just emu nerdaxe-gamma`, `just emu bitaxe-601 --headless 60`.

## Installing with Nix

The flake also packages the emulator: `nix build` gives `result/bin/bitaxe-emu`
and `result/bin/esp32s3-run`, and `nix run github:bitaxeorg/bitaxe-emu-rs` runs
it. The package fetches the ESP32-S3 ROM image, so `--rom` is not needed, and
installs a desktop entry with its icon ("Bitaxe Emulator"). The window's title is
"Bitaxe emulator"; it sets no Wayland app_id, so window rules match the title
(Hyprland: `windowrule = float on, match:title ^(Bitaxe emulator)$`).

On NixOS, with the system configuration in a flake:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    bitaxe-emu = {
      url = "github:bitaxeorg/bitaxe-emu-rs";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, bitaxe-emu, ... }: {
    nixosConfigurations.my-machine = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        bitaxe-emu.nixosModules.default
        { programs.bitaxe-emu.enable = true; }
      ];
    };
  };
}
```

Or, without the module: `nixpkgs.overlays = [ bitaxe-emu.overlays.default ];`
then `environment.systemPackages = [ pkgs.bitaxe-emu ];` (the same overlay
works in Home Manager's `home.packages`). Both build with the system's nixpkgs.

rax and esp32s3-rax are fetched from GitHub at the revisions pinned in
`nix/rax.nix` and `nix/esp32s3-rax.nix`; after a change of either, push it, put
the new commit in `rev`, empty `hash`, and `nix build` prints the hash to write
there. A new revision of emu-net in `Cargo.lock` (esp32s3-rax takes it by
git) needs the same for its hash in `nix/package.nix`.

## Limits

- The radio is not emulated: its registers answer the calibration polls, and
  frames are exchanged whole with the emulated network (see Wi-Fi). Its
  security is WPA2-Personal with CCMP, or none: no WPA3, WEP or TKIP.
  ESP-Miner cannot join an open network (it reads an empty password back as
  its build default, `mypassword`, then requires WPA2); it joins the default
  WPA2 one.
- Hashing on the host is far slower than the chips: at the usual ticket
  difficulties a nonce is rare. The chips' hash counters run at full rate, so
  ESP-Miner, which reads its hashrate from them, sees the expected figure, but
  its self-test also counts nonces and fails its total hashrate check:
  `--skip-self-test` skips it. Holding BOOT does not, on ESP-Miner since
  `3a09ea0` (v2.15.4 included): LVGL's keypad input sends no event while
  nothing in its group has focus, and the object ESP-Miner adds to the group
  is hidden, so the long press is never seen.
- The interpreter runs at about 60 MIPS for both cores together (some 180 host
  instructions per emulated one): a busy firmware runs below real time, an
  idle one faster (the time a core spends in WAITI is skipped). After boot,
  ESP-Miner runs at about 1.4× real time and esp-miner-rs at about 30×. The
  window shows the speed.
- The power, thermal and fan figures come from a simple model, not from
  measurements of each board.
- ESP-Miner runs (both cores, the octal PSRAM, the display, the regulator, the
  fans and the ASIC chain) from its release images; its CI image holds no board
  settings.

## Licenses

The code is licensed under the GNU General Public License, version 3 or (at your
option) any later version (`GPL-3.0-or-later`); see `LICENSE`. The board pictures
in `assets/` are rendered from the boards' KiCad projects by
`assets/render-boards.sh`:

| Picture | KiCad project (revision) | Licence |
|---|---|---|
| `gamma-front.png` (600 to 603, and 650, which has no published design) | bitaxeorg/bitaxeGamma (601) | CERN-OHL-S-2.0 |
| `max-front.png` | bitaxeorg/bitaxeMax (v2.2) | CERN-OHL-S-2.0 |
| `ultra-205-front.png` (201, 202, 205) | bitaxeorg/bitaxeUltra (205) | CERN-OHL-S-2.0 |
| `ultra-204-front.png` | bitaxeorg/bitaxeUltra (204) | GPL-3.0 |
| `ultra-207-front.png` | bitaxeorg/bitaxeUltra (207) | GPL-3.0 |
| `supra-401-front.png` (400, 401), `supra-403-front.png` (402, 403) | bitaxeorg/bitaxeSupra (401, 403) | CERN-OHL-S-2.0 |
| `hex-front.png` (302, 303) | bitaxeorg/ultraHex (303) | MIT |
| `suprahex-front.png` (701, 702) | bitaxeorg/supraHex (701) | GPL-3.0 |
| `gammaturbo-front.png` | bitaxeorg/BitaxeGT (800x) | CERN-OHL-S-2.0 |
| `najaduo-front.png` | bitaxeorg/naja-duo (1201) | CERN-OHL-S-2.0 |
| `nerdaxe-front.png`, `nerdaxe-gamma-front.png`, `nerdaxe-gaia-front.png` | BitMaker-hub/NerdAxe (branches `ultra-500Ghs`, `gamma-1,2Ths` rev 2.3, `gaia-2,4Ths` rev 1.2) | GPL-3.0 |
| `gammahex-front.png` | bitaxeorg/BitaxeGammaHex (1300) | CERN-OHL-S-2.0 |
| `nerdqaxe-plus-front.png`, `nerdqaxe-plus-plus-front.png` | shufps/qaxe (rev 5.0, rev 5.1.2) | CERN-OHL-S-2.0 |

The pictures are built into the binary. Where a design has no display module or
fan in its 3D models, the window places them where they mount.

`assets/esp32s3-bootloader.bin` is the ESP-IDF 2nd-stage bootloader for the
ESP32-S3 that espflash 4.6.0 writes with `--flash-size 16mb` (Apache-2.0); it is
built into the binary too.
