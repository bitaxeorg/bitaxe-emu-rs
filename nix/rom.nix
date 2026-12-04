# The ESP32-S3 internal ROM image, the default of `--rom`: given to esp32s3-rax
# as `ESP32S3_ROM` at build time, by the package and by the development shell.
{ fetchurl }:

fetchurl {
  url = "https://raw.githubusercontent.com/espressif/qemu/esp-develop-9.2.2-20261109/pc-bios/esp32s3_rev0_rom.bin";
  hash = "sha256-tccJDMIu/OUcEyPO8xypb81nOlsdGxAX4hnTk/JlmRM=";
}
