//! A Bitaxe board around its ESP32-S3: the core regulator, the fan controller
//! and temperature sensors, the display, the BM13xx chain on UART1, the reset
//! and power lines of the chips and the BOOT button, and a power and thermal
//! model tying them. [`spec::BOARDS`] says what each board carries.

pub mod bm13xx;
pub mod i2c_log;
pub mod oled;
pub mod sh1107;
pub mod spec;
pub mod ssd1306;
pub mod st7789;
pub mod thermal;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use esp32s3_rax::devices::efuse::Efuse;
use esp32s3_rax::devices::i2c::I2cDevice;
use esp32s3_rax::devices::{PeripheralsConfig, STRAP_SPI_BOOT};
use esp32s3_rax::machine::{Esp32s3, Esp32s3Config, Event, TICK_HZ};

use bm13xx::Chain;
use ds4432::Output;
use ds4432::model::Ds4432;
use emc230x::model::{Emc230x, Variant as Emc230xVariant};
use emc2101::model::{Diode, DiodeFault, Emc2101};
use emc2103::model::{Emc2103, Straps, trip_set_celsius};
use emc2103::{Channel, Product};
use i2c_log::I2cLog;
use ina260::model::Ina260;
use spec::{Spec, Spot};
use st7789::St7789;
use thermal::Thermal;
use tmp1075::model::Tmp1075;
use tps546::model::Tps546;
use tps53647::model::Tps53647;

/// I2C addresses on the boards.
pub const TPS546_ADDR: u8 = 0x24;
pub const TPS53647_ADDR: u8 = 0x71;
pub const EMC2101_ADDR: u8 = 0x4c;
pub const EMC2103_ADDR: u8 = 0x2e;
pub const DS4432_ADDR: u8 = 0x48;
pub const INA260_ADDR: u8 = 0x40;
pub const OLED_ADDR: u8 = 0x3c;
/// OLED rows (0.91" 128×32 panel).
pub const OLED_ROWS: usize = 32;

/// GPIOs of the ESP32-S3 on the boards.
pub const BOOT_GPIO: usize = 0;
pub const ASIC_NRST_GPIO: usize = 1;
/// PWR_EN of the DAC regulator (active low) and of the TPS53647 (active high).
pub const POWER_GPIO: usize = 10;
/// VR_RDY of the TPS53647, pulled up to the 3.3 V supply.
pub const VR_RDY_GPIO: usize = 11;
/// The DC jack's sense on the boards that have one (high with a plug in).
pub const JACK_SENSE_GPIO: usize = 12;
pub const LCD_RESET_GPIO: usize = 5;
pub const LCD_POWER_GPIO: usize = 15;
pub const LCD_BACKLIGHT_GPIO: usize = 38;
/// ADC1 channel of GPIO2, the core voltage on the DAC boards.
const VCORE_ADC_CHANNEL: usize = 1;

/// The ASIC UART.
const ASIC_UART: usize = 1;

/// TPS40305 feedback: reference voltage and divider (RA, RB).
const TPS40305_VFB: f32 = 0.6;
const TPS40305_RA: f32 = 4990.0;
const TPS40305_RB: f32 = 3320.0;
/// Efficiency of the core regulator, and the power of the rest of the board, W.
const REGULATOR_EFFICIENCY: f32 = 0.9;
const BOARD_POWER: f32 = 0.8;
/// Input path resistance, ohms.
const INPUT_RESISTANCE: f32 = 0.01;
/// The TMP1075 board sensors read this much below the chips or the regulator next to them, °C.
const TMP1075_BELOW_PART: f32 = 10.0;
/// The EMC2101 internal sensor next to the chip reads this much below it, °C.
const INTERNAL_SENSOR_BELOW_CHIP: f32 = 5.0;
/// The chips are off below this core voltage, V.
const MIN_CHIP_VOLTAGE: f32 = 0.3;

/// Output of the TPS40305 with `current` A sourced into its feedback node.
fn tps40305_vout(current: f32) -> f32 {
    // Kirchhoff at the feedback node: (vout - VFB) / RA + I = VFB / RB.
    (TPS40305_VFB + TPS40305_RA * (TPS40305_VFB / TPS40305_RB - current)).max(0.0)
}

/// A device the machine owns on its I2C bus and the board reads.
pub struct Shared<T>(pub Arc<Mutex<T>>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T> Shared<T> {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, T> {
        self.0.lock().unwrap()
    }
}

impl<T: I2cDevice> I2cDevice for Shared<T> {
    fn start(&mut self, read: bool) -> bool {
        self.0.lock().unwrap().start(read)
    }
    fn write(&mut self, byte: u8) -> bool {
        self.0.lock().unwrap().write(byte)
    }
    fn read(&mut self, ack: bool) -> u8 {
        self.0.lock().unwrap().read(ack)
    }
    fn stop(&mut self) {
        self.0.lock().unwrap().stop()
    }
}

fn shared<T>(v: T) -> Shared<T> {
    Shared(Arc::new(Mutex::new(v)))
}

/// A part that leaves its addressings unacknowledged: the first `left` of them, or all with
/// `None`, as a part a reset left deaf for a moment, or an absent one.
struct Deaf {
    part: Box<dyn I2cDevice>,
    left: Option<u32>,
}

impl I2cDevice for Deaf {
    fn start(&mut self, read: bool) -> bool {
        match &mut self.left {
            None => return false,
            Some(0) => {}
            Some(n) => {
                *n -= 1;
                return false;
            }
        }
        self.part.start(read)
    }
    fn write(&mut self, byte: u8) -> bool {
        self.part.write(byte)
    }
    fn read(&mut self, ack: bool) -> u8 {
        self.part.read(ack)
    }
    fn stop(&mut self) {
        self.part.stop()
    }
}

/// A part the board's input feeds: silent without it.
struct Supplied {
    part: Box<dyn I2cDevice>,
    input: Arc<AtomicBool>,
}

impl I2cDevice for Supplied {
    fn start(&mut self, read: bool) -> bool {
        self.input.load(Ordering::Relaxed) && self.part.start(read)
    }
    fn write(&mut self, byte: u8) -> bool {
        self.input.load(Ordering::Relaxed) && self.part.write(byte)
    }
    fn read(&mut self, ack: bool) -> u8 {
        if self.input.load(Ordering::Relaxed) {
            self.part.read(ack)
        } else {
            0xff
        }
    }
    fn stop(&mut self) {
        self.part.stop()
    }
}

/// `part` at `address`, deaf when `BITAXE_EMU_I2C_DEAF` names that address:
/// `<address>[:<count>]` (the 7-bit address in hex, with or without `0x`), the part leaving its
/// first `count` addressings unacknowledged, or every one without a count.
fn on_bus(address: u8, part: Box<dyn I2cDevice>) -> Box<dyn I2cDevice> {
    let Ok(setting) = std::env::var("BITAXE_EMU_I2C_DEAF") else {
        return part;
    };
    let (deaf, count) = match setting.split_once(':') {
        Some((a, n)) => (a, n.parse().ok()),
        None => (setting.as_str(), None),
    };
    let deaf = u8::from_str_radix(deaf.trim_start_matches("0x"), 16).ok();
    if deaf != Some(address) {
        return part;
    }
    match count {
        Some(n) => eprintln!("I2C 0x{address:02x}: deaf to its first {n} addressings"),
        None => eprintln!("I2C 0x{address:02x}: deaf"),
    }
    Box::new(Deaf { part, left: count })
}

/// The values a TPS546D24A's pins give it: VOUT_COMMAND, VOUT_MIN and VOUT_MAX in VOUT_MODE's
/// exponent at power-up (-9), VOUT_SCALE_LOOP in LINEAR11 with exponent -7, the overcurrent
/// limits with exponent -2; its address and its other pins at their defaults.
fn tps546_straps(pins: spec::Tps546Pins) -> tps546::model::Straps {
    let vout = |volts: f32| (volts * 512.0).round() as u16;
    let linear11 = |value: f32, exponent: i32| {
        (((exponent as u16) & 0x1f) << 11)
            | (((value * 2f32.powi(-exponent)).round() as u16) & 0x7ff)
    };
    tps546::model::Straps {
        address: TPS546_ADDR,
        vout_command: vout(pins.vout),
        vout_scale_loop: linear11(pins.scale_loop, -7),
        vout_max: vout(pins.vout_max),
        vout_min: vout(pins.vout_min),
        iout_oc_fault_limit: linear11(pins.oc_fault, -2),
        iout_oc_warn_limit: linear11(pins.oc_warn, -2),
        stack_config: u16::from(pins.slaves),
        ..tps546::model::Straps::default()
    }
}

pub enum Regulator {
    Dac {
        dac: Shared<Ds4432>,
        monitor: Shared<Ina260>,
        rfs_ohm: f32,
    },
    Tps546(Shared<Tps546>),
    Tps53647(Shared<Tps53647>),
}

pub enum Fans {
    Emc2101(Shared<Emc2101>),
    Emc2103(Shared<Emc2103>),
    Emc2302 {
        fans: Shared<Emc230x>,
        sensors: [(Shared<Tmp1075>, Spot); 2],
    },
}

pub enum Screen {
    Oled(Shared<oled::Oled>),
    Lcd(St7789),
}

/// What the board measures and shows, for the window.
#[derive(Clone, Debug, Default)]
pub struct Readings {
    /// Output of the core regulator (all domains), V, when on.
    pub vcore: Option<f32>,
    pub input_v: f32,
    pub input_a: f32,
    /// Duty of each fan, 0..=1.
    pub fan_duty: Vec<f32>,
}

pub struct Board {
    pub spec: &'static Spec,
    pub machine: Esp32s3,
    pub regulator: Regulator,
    pub fans: Fans,
    pub screen: Screen,
    pub chain: Chain,
    pub thermal: Thermal,
    pub readings: Readings,
    /// The transfers of the part `BITAXE_EMU_I2C_LOG` names.
    pub i2c_log: I2cLog,
    /// The board has its input.
    input: Arc<AtomicBool>,
    /// The board's time when the regulator's clock read 0, ns.
    regulator_since: u64,
    /// Where to write the flash back (settings, OTA) when the emulator stops.
    pub flash_path: Option<std::path::PathBuf>,
    /// The accessory on the Bitaxe Accessory Port, when `BITAXE_EMU_BAP_PORT` names a port.
    bap: Option<Accessory>,
    last_update: u64,
}

/// The UART of the Bitaxe Accessory Port.
const BAP_UART: usize = 2;

/// A TCP client on a local port, the accessory on the Bitaxe Accessory Port: its bytes go to
/// UART2, and UART2's to it.
struct Accessory {
    listener: std::net::TcpListener,
    client: Option<std::net::TcpStream>,
}

impl Accessory {
    fn from_env() -> Option<Self> {
        let port: u16 = std::env::var("BITAXE_EMU_BAP_PORT").ok()?.parse().ok()?;
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).ok()?;
        listener.set_nonblocking(true).ok()?;
        Some(Self {
            listener,
            client: None,
        })
    }

    /// Bytes from the accessory, and sends it `to_accessory`.
    fn exchange(&mut self, to_accessory: &[u8]) -> Vec<u8> {
        use std::io::{ErrorKind, Read, Write};
        if self.client.is_none()
            && let Ok((stream, _)) = self.listener.accept()
        {
            let _ = stream.set_nonblocking(true);
            self.client = Some(stream);
        }
        let mut received = Vec::new();
        let Some(client) = &mut self.client else {
            return received;
        };
        let mut buf = [0u8; 256];
        let mut lost = client.write_all(to_accessory).is_err();
        loop {
            match client.read(&mut buf) {
                Ok(0) => {
                    lost = true;
                    break;
                }
                Ok(n) => received.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    lost = true;
                    break;
                }
            }
        }
        if lost {
            self.client = None;
        }
        received
    }
}

impl Board {
    pub fn new(spec: &'static Spec, rom: Vec<u8>, flash: Vec<u8>, mac: [u8; 6]) -> Self {
        let mut machine = Esp32s3::new(Esp32s3Config {
            rom,
            periph: PeripheralsConfig {
                flash,
                // The ESP32-S3 modules of the boards carry 8 MB of octal PSRAM.
                psram: 8 << 20,
                efuse: Efuse::with_mac(mac),
                strap: STRAP_SPI_BOOT,
            },
        });
        if spec.jack_sense {
            machine.periph().gpio.set_input(JACK_SENSE_GPIO, Some(true));
        }
        let i2c = &mut machine.periph().i2c[0];
        let input = Arc::new(AtomicBool::new(true));
        let supplied = |part: Box<dyn I2cDevice>| -> Box<dyn I2cDevice> {
            Box::new(Supplied {
                part,
                input: input.clone(),
            })
        };
        let i2c_log = I2cLog::from_env();
        let on_bus = |address, part| i2c_log.on_bus(address, on_bus(address, part));
        let regulator = match spec.vcore {
            spec::Vcore::Dac { rfs_ohm } => {
                let dac = shared(Ds4432::new());
                let monitor = shared(Ina260::new());
                monitor.lock().set_bus_voltage(spec.input_v);
                i2c.attach(DS4432_ADDR, on_bus(DS4432_ADDR, Box::new(dac.clone())));
                i2c.attach(INA260_ADDR, on_bus(INA260_ADDR, Box::new(monitor.clone())));
                Regulator::Dac {
                    dac,
                    monitor,
                    rfs_ohm,
                }
            }
            spec::Vcore::Tps546(pins) => {
                let mut tps = Tps546::with_straps(tps546_straps(pins));
                tps.set_input_voltage(spec.input_v);
                tps.set_control(pins.en_gpio.is_none());
                let tps = shared(tps);
                let part = supplied(Box::new(tps.clone()));
                i2c.attach(TPS546_ADDR, on_bus(TPS546_ADDR, part));
                Regulator::Tps546(tps)
            }
            spec::Vcore::Tps53647 => {
                let mut tps = Tps53647::with_straps(tps53647::model::Straps {
                    address: TPS53647_ADDR,
                    phases: spec.phases,
                    ..tps53647::model::Straps::default()
                });
                tps.set_input_voltage(spec.input_v);
                let tps = shared(tps);
                let part = supplied(Box::new(tps.clone()));
                i2c.attach(TPS53647_ADDR, on_bus(TPS53647_ADDR, part));
                Regulator::Tps53647(tps)
            }
        };
        let fans = match spec.cooling {
            spec::Cooling::Emc2101 {
                internal_sensor,
                pull_up,
            } => {
                let mut emc = Emc2101::with_pull_up(emc2101::Product::EMC2101R, pull_up);
                if internal_sensor {
                    // DP and DN are left open.
                    emc.set_diode_fault(Some(DiodeFault::Open));
                }
                let emc = shared(emc);
                i2c.attach(EMC2101_ADDR, on_bus(EMC2101_ADDR, Box::new(emc.clone())));
                Fans::Emc2101(emc)
            }
            spec::Cooling::Emc2103 { shdn_sel, .. } => {
                let straps = Straps {
                    shdn_sel,
                    trip_celsius: trip_set_celsius(None),
                };
                let mut emc = Emc2103::new(Product::EMC2103_2_4, straps);
                // No diode in anti-parallel with External Diode 2.
                emc.set_diode_fault(Channel::External3, true);
                let emc = shared(emc);
                i2c.attach(EMC2103_ADDR, on_bus(EMC2103_ADDR, Box::new(emc.clone())));
                Fans::Emc2103(emc)
            }
            spec::Cooling::Emc2302 {
                address,
                sensor,
                spots,
            } => {
                let fans = shared(Emc230x::new(Emc230xVariant::Emc2302, address));
                i2c.attach(address, on_bus(address, Box::new(fans.clone())));
                let sensors = spots.map(|(address, spot)| {
                    let sensor = shared(Tmp1075::with_variant(sensor, address));
                    i2c.attach(address, on_bus(address, Box::new(sensor.clone())));
                    (sensor, spot)
                });
                Fans::Emc2302 { fans, sensors }
            }
        };
        let screen = match spec.display {
            spec::Display::Oled => {
                let oled = shared(oled::Oled::from_env());
                i2c.attach(OLED_ADDR, on_bus(OLED_ADDR, Box::new(oled.clone())));
                Screen::Oled(oled)
            }
            spec::Display::St7789 { .. } => Screen::Lcd(St7789::default()),
        };
        Board {
            spec,
            machine,
            regulator,
            fans,
            screen,
            chain: Chain::from_env(spec.asic, spec.chips),
            thermal: Thermal::new(spec.chips, spec.fans()),
            readings: Readings {
                input_v: spec.input_v,
                ..Readings::default()
            },
            i2c_log,
            input,
            regulator_since: 0,
            flash_path: None,
            bap: Accessory::from_env(),
            last_update: 0,
        }
    }

    /// Writes the flash back to [`Board::flash_path`] if it changed.
    pub fn save_flash(&mut self) {
        let Some(path) = self.flash_path.clone() else {
            return;
        };
        let flash = &mut self.machine.periph().flash;
        if flash.dirty {
            match std::fs::write(&path, &flash.data) {
                Ok(()) => flash.dirty = false,
                Err(e) => eprintln!("cannot save the flash to {}: {e}", path.display()),
            }
        }
    }

    /// Emulated time, seconds.
    pub fn seconds(&self) -> f64 {
        self.machine.now as f64 / TICK_HZ as f64
    }

    /// Presses (true) or releases the BOOT button.
    pub fn set_boot_button(&mut self, pressed: bool) {
        let level = if pressed { Some(false) } else { None };
        if self.machine.periph().gpio.set_input(BOOT_GPIO, level) {
            self.machine.periph().irq_dirty = true;
        }
    }

    /// The RESET button: the chip restarts from its ROM, the board stays powered.
    pub fn reset(&mut self) {
        self.machine.reset();
        self.chain.set_reset(true);
    }

    /// Cuts the board's input or gives it back, the ESP32-S3 staying powered (by its USB port).
    pub fn set_input(&mut self, on: bool) {
        let was_on = self.input.swap(on, Ordering::Relaxed);
        if was_on || !on {
            return;
        }
        let now_ns = self.now_ns();
        let regulator_now = match &self.regulator {
            Regulator::Tps546(tps) => {
                let mut tps = tps.lock();
                tps.power_on_reset();
                tps.now()
            }
            Regulator::Tps53647(tps) => {
                let mut tps = tps.lock();
                tps.power_on_reset();
                tps.now()
            }
            Regulator::Dac { .. } => return,
        };
        self.regulator_since = now_ns.saturating_sub(regulator_now);
    }

    /// The voltage on the board's input before its path's resistance, V.
    fn input_v(&self) -> f32 {
        if self.input.load(Ordering::Relaxed) {
            self.spec.input_v
        } else {
            0.0
        }
    }

    /// Runs the machine until `deadline` (ticks), exchanging the board signals
    /// every `step` ticks. Returns the machine events.
    pub fn run_until(&mut self, deadline: u64, step: u64) -> Vec<Event> {
        let mut events = Vec::new();
        while self.machine.now < deadline {
            let until = (self.machine.now + step).min(deadline);
            while self.machine.now < until {
                // Each event of the ASIC UART ends a run, so that the chips take each byte at
                // the rate it left at, before the firmware may change it.
                let now = self.machine.now;
                let next = self.machine.periph().uart[ASIC_UART]
                    .next_event()
                    .map_or(until, |t| t.clamp(now + 1, until));
                if let Some(ev) = self.machine.run_until(next) {
                    if ev == Event::Reset {
                        self.chain.set_reset(true);
                    }
                    events.push(ev);
                }
                self.feed_chain();
            }
            self.exchange();
        }
        events
    }

    /// The level the chip drives on `gpio`, if its output is enabled.
    fn output(&mut self, gpio: usize) -> Option<bool> {
        self.machine.periph().gpio.output(gpio)
    }

    /// Runs the core regulator up to the board's time `now_ns`, and gives its output voltage
    /// (all domains), V, when on.
    fn regulator_output(&mut self, now_ns: u64) -> Option<f32> {
        let input = self.input.load(Ordering::Relaxed);
        let power = self.output(POWER_GPIO);
        let en_uvlo = match self.spec.vcore {
            spec::Vcore::Tps546(pins) => pins.en_gpio.map(|gpio| self.output(gpio) == Some(true)),
            _ => None,
        };
        let regulator_ns = now_ns.saturating_sub(self.regulator_since);
        let vout = match &self.regulator {
            Regulator::Tps546(tps) => {
                let mut tps = tps.lock();
                if let Some(high) = en_uvlo {
                    tps.set_control(high);
                }
                let elapsed = regulator_ns.saturating_sub(tps.now());
                tps.advance(elapsed);
                tps.output_voltage()
            }
            Regulator::Tps53647(tps) => {
                let mut tps = tps.lock();
                tps.set_enable(power == Some(true));
                let elapsed = regulator_ns.saturating_sub(tps.now());
                tps.advance(elapsed);
                tps.output_voltage()
            }
            Regulator::Dac { dac, rfs_ohm, .. } if power == Some(false) => {
                tps40305_vout(dac.lock().current(Output::Zero, *rfs_ohm))
            }
            Regulator::Dac { .. } => 0.0,
        };
        (input && vout > 0.0).then_some(vout)
    }

    /// The board's time, ns.
    fn now_ns(&self) -> u64 {
        (u128::from(self.machine.now) * 1_000_000_000 / u128::from(TICK_HZ)) as u64
    }

    /// Gives the chips the bytes the ASIC UART sent, at its rate.
    fn feed_chain(&mut self) {
        let now_ns = self.now_ns();
        let uart = &mut self.machine.periph().uart[ASIC_UART];
        if uart.tx_out.is_empty() {
            return;
        }
        let baud = u32::try_from(uart.baud()).unwrap_or(u32::MAX);
        let bytes: Vec<u8> = uart.tx_out.drain(..).collect();
        self.chain.receive(now_ns, baud, &bytes);
    }

    /// Moves the signals between the chip and the board.
    fn exchange(&mut self) {
        let now = self.machine.now;
        let now_ns = self.now_ns();
        let spec = self.spec;
        // The chips run with their core voltage and their other supplies, while NRST is high.
        let vcore = self.regulator_output(now_ns);
        let vout = vcore.unwrap_or(0.0);
        let vchip = vout / spec.domains as f32;
        let ldos = spec
            .ldo_enable
            .is_none_or(|gpio| self.output(gpio) == Some(true));
        let powered = ldos && vchip >= MIN_CHIP_VOLTAGE;
        let nrst = self.output(ASIC_NRST_GPIO).unwrap_or(false);
        self.chain.set_reset(!nrst || !powered);
        self.exchange_vr_ready();
        // ASIC UART.
        self.feed_chain();
        self.chain.update(now_ns);
        let responses = self.chain.responses();
        if !responses.is_empty() {
            self.machine.periph().uart[ASIC_UART].receive(&responses, now);
            self.machine.periph().irq_dirty = true;
        }
        self.exchange_screen();
        if let Some(bap) = &mut self.bap {
            let uart = &mut self.machine.periph().uart[BAP_UART];
            let out: Vec<u8> = uart.tx_out.drain(..).collect();
            let received = bap.exchange(&out);
            if !received.is_empty() {
                self.machine.periph().uart[BAP_UART].receive(&received, now);
                self.machine.periph().irq_dirty = true;
            }
        }

        // Power and temperatures.
        let dt = (now - self.last_update) as f32 / TICK_HZ as f32;
        self.last_update = now;
        for (index, &celsius) in self.thermal.chips.iter().enumerate() {
            self.chain.set_die_temperature(index, celsius);
            self.chain.set_core_voltage(index, vchip);
        }
        let chip_power = if powered {
            Thermal::chip_power(
                spec.asic,
                vchip,
                self.chain.frequency_mhz(),
                self.chain.hashing(),
            )
        } else {
            0.0
        };
        let core_power = chip_power * spec.chips as f32;
        let iout = if vout > 0.1 { core_power / vout } else { 0.0 };
        let duties = match &self.fans {
            Fans::Emc2101(emc) => vec![emc.lock().fan_output()],
            Fans::Emc2103(emc) => vec![emc.lock().pwm_duty()],
            Fans::Emc2302 { fans, .. } => {
                let fans = fans.lock();
                vec![fans.pwm_duty(0), fans.pwm_duty(1)]
            }
        };
        // The input also feeds the fans, and the board but when it is cut.
        let mut input_v = self.input_v();
        let mut input_a = 0.0;
        if input_v > 0.0 {
            self.thermal
                .step(dt, chip_power, &duties, iout, spec.phases);
            input_a = (core_power / REGULATOR_EFFICIENCY + BOARD_POWER) / input_v;
            input_v -= INPUT_RESISTANCE * input_a;
        } else {
            let stopped = vec![0.0; duties.len()];
            self.thermal
                .step(dt, chip_power, &stopped, iout, spec.phases);
        }
        self.readings = Readings {
            vcore,
            input_v,
            input_a,
            fan_duty: duties,
        };

        let th = &self.thermal;
        match &self.regulator {
            Regulator::Tps546(tps) => {
                let mut tps = tps.lock();
                tps.set_input_voltage(input_v);
                tps.set_load_current(iout);
                tps.set_temperature(th.vr_temp);
            }
            Regulator::Tps53647(tps) => {
                let mut tps = tps.lock();
                tps.set_input_voltage(input_v);
                // Its 5 V supply is made from the input.
                tps.set_v5(input_v.min(5.0));
                tps.set_load_current(iout);
                tps.set_temperature(th.vr_temp);
            }
            Regulator::Dac { monitor, .. } => {
                let mut ina = monitor.lock();
                ina.set_bus_voltage(input_v);
                ina.set_current(input_a);
                let elapsed = now_ns.saturating_sub(ina.now());
                ina.advance(elapsed);
            }
        }
        // The fan controllers' conversions and fan drivers run up to the board's time.
        match (&self.fans, spec.cooling) {
            (
                Fans::Emc2101(emc),
                spec::Cooling::Emc2101 {
                    internal_sensor, ..
                },
            ) => {
                let mut emc = emc.lock();
                let internal = if internal_sensor {
                    th.chips[0] - INTERNAL_SENSOR_BELOW_CHIP
                } else {
                    th.board_temp
                };
                emc.set_temperature(Diode::Internal, internal);
                emc.set_temperature(Diode::External, th.chips[0]);
                emc.set_fan_rpm(th.fans[0]);
                let elapsed = now_ns.saturating_sub(emc.now());
                emc.advance(elapsed);
            }
            (Fans::Emc2103(emc), spec::Cooling::Emc2103 { diodes, .. }) => {
                let mut emc = emc.lock();
                emc.set_temperature(Channel::Internal, th.board_temp);
                emc.set_temperature(Channel::External1, th.chips[diodes[0]]);
                emc.set_temperature(Channel::External2, th.chips[diodes[1]]);
                emc.set_fan_rpm(th.fans[0]);
                let elapsed = now_ns.saturating_sub(emc.now());
                emc.advance(elapsed);
            }
            (Fans::Emc2302 { fans, sensors }, _) => {
                {
                    let mut fans = fans.lock();
                    fans.set_fan_rpm(0, th.fans[0]);
                    fans.set_fan_rpm(1, th.fans[1]);
                    let elapsed = now_ns.saturating_sub(fans.now());
                    fans.advance(elapsed);
                }
                let (first, second) = th.chips.split_at(th.chips.len().div_ceil(2));
                let warmest = |chips: &[f32]| chips.iter().copied().fold(f32::MIN, f32::max);
                for (sensor, spot) in sensors {
                    let part = match spot {
                        Spot::HalfOfChips(0) => warmest(first),
                        Spot::HalfOfChips(_) => warmest(second),
                        Spot::Chips => th.hottest(),
                        Spot::Regulator => th.vr_temp,
                    };
                    let mut sensor = sensor.lock();
                    sensor.set_temperature((part - TMP1075_BELOW_PART).max(thermal::AMBIENT));
                    let elapsed = now_ns.saturating_sub(sensor.now());
                    sensor.advance(elapsed);
                }
            }
            _ => {}
        }
        if matches!(self.regulator, Regulator::Dac { .. }) {
            let mv = (vout * 1000.0).round() as u32;
            self.machine
                .periph()
                .sens
                .set_adc1_mv(VCORE_ADC_CHANNEL, mv);
        }
    }

    /// Drives the TPS53647's VR_RDY, an open drain that only holds the line low with its supply.
    fn exchange_vr_ready(&mut self) {
        let Regulator::Tps53647(tps) = &self.regulator else {
            return;
        };
        let ready = !self.input.load(Ordering::Relaxed) || tps.lock().vr_ready();
        let gpio = &mut self.machine.periph().gpio;
        if gpio.drive[VR_RDY_GPIO] != Some(ready) && gpio.set_input(VR_RDY_GPIO, Some(ready)) {
            self.machine.periph().irq_dirty = true;
        }
    }

    /// Hands the LCD bus transfers to the panel and follows its control lines.
    fn exchange_screen(&mut self) {
        if !matches!(self.screen, Screen::Lcd(_)) {
            return;
        }
        let in_reset = self.output(LCD_RESET_GPIO) == Some(false);
        let writes: Vec<_> = self.machine.periph().lcd_cam.out.drain(..).collect();
        let Screen::Lcd(lcd) = &mut self.screen else {
            return;
        };
        if in_reset {
            lcd.reset();
            return;
        }
        for w in writes {
            lcd.transfer(&w.cmd, &w.data);
        }
    }

    /// The colour LCD is lit: panel power and backlight on.
    pub fn lcd_lit(&mut self) -> bool {
        self.output(LCD_POWER_GPIO) != Some(false) && self.output(LCD_BACKLIGHT_GPIO) == Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::bm13xx::Asic;
    use super::*;

    /// The ESP32-S3 drives `gpio` at `level`, by GPIO_OUT and GPIO_ENABLE's set and clear registers.
    fn drive(board: &mut Board, gpio: usize, level: bool) {
        let gpios = &mut board.machine.periph().gpio;
        gpios.write(if level { 0x08 } else { 0x0c }, 1 << gpio);
        gpios.write(0x24, 1 << gpio);
    }

    /// Lets `ms` milliseconds go by on the board, its ESP32-S3 stopped.
    fn wait(board: &mut Board, ms: u64) {
        for _ in 0..ms {
            board.machine.now += TICK_HZ / 1000;
            board.exchange();
        }
    }

    /// The part at `address` acknowledges it.
    fn answers(board: &mut Board, address: u8) -> bool {
        let devices = &mut board.machine.periph().i2c[0].devices;
        let Some(part) = devices.get_mut(&address) else {
            return false;
        };
        let answered = part.start(false);
        part.stop();
        answered
    }

    fn vr_ready(board: &mut Board) -> bool {
        board.machine.periph().gpio.inputs() >> VR_RDY_GPIO & 1 != 0
    }

    fn nerdqaxe(name: &str) -> Board {
        let spec = spec::find(name).unwrap();
        Board::new(spec, Vec::new(), vec![0xff; 1 << 20], [2, 0, 0, 0, 0, 1])
    }

    #[test]
    fn nerdqaxe_chips_need_all_their_supplies_and_reset_high() {
        const LDO_EN: usize = 13;
        for (name, chips) in [
            ("nerdqaxe-plus", Asic::Bm1368),
            ("nerdqaxe-plus-plus", Asic::Bm1370),
        ] {
            let mut board = nerdqaxe(name);
            assert_eq!((board.spec.asic, board.spec.chips), (chips, 4));
            wait(&mut board, 5);
            assert_eq!(board.readings.vcore, None);
            assert!(!vr_ready(&mut board));
            drive(&mut board, ASIC_NRST_GPIO, true);
            drive(&mut board, LDO_EN, true);
            wait(&mut board, 5);
            assert!(board.chain.in_reset(), "without the core voltage");
            drive(&mut board, POWER_GPIO, true);
            wait(&mut board, 10);
            assert!(board.readings.vcore.is_some_and(|v| v > 0.9));
            assert!(vr_ready(&mut board));
            assert!(!board.chain.in_reset());
            drive(&mut board, LDO_EN, false);
            wait(&mut board, 1);
            assert!(board.chain.in_reset(), "without the LDOs");
            assert!(board.readings.vcore.is_some());
            drive(&mut board, LDO_EN, true);
            drive(&mut board, ASIC_NRST_GPIO, false);
            wait(&mut board, 1);
            assert!(board.chain.in_reset(), "with RESET low");
        }
    }

    #[test]
    fn nerdqaxe_regulator_answers_with_the_input_only() {
        let mut board = nerdqaxe("nerdqaxe-plus-plus");
        drive(&mut board, POWER_GPIO, true);
        wait(&mut board, 10);
        assert!(answers(&mut board, TPS53647_ADDR));
        assert!(!answers(&mut board, TPS546_ADDR));
        board.set_input(false);
        wait(&mut board, 10);
        assert!(!answers(&mut board, TPS53647_ADDR));
        assert!(answers(&mut board, 0x2e) && answers(&mut board, 0x48));
        assert_eq!((board.readings.vcore, board.readings.input_v), (None, 0.0));
        // Nothing holds the line low any more.
        assert!(vr_ready(&mut board));
        board.set_input(true);
        wait(&mut board, 1);
        assert!(answers(&mut board, TPS53647_ADDR));
        assert!(!vr_ready(&mut board), "the output starts again");
        wait(&mut board, 10);
        assert!(board.readings.vcore.is_some() && vr_ready(&mut board));
    }

    #[test]
    fn nerdqaxe_revision_7_has_the_other_regulator() {
        let mut board = nerdqaxe("nerdqaxe-plus-plus-rev7");
        wait(&mut board, 10);
        assert!(answers(&mut board, TPS546_ADDR));
        assert!(!answers(&mut board, TPS53647_ADDR));
        assert_eq!(board.readings.vcore, None);
        drive(&mut board, POWER_GPIO, true);
        wait(&mut board, 20);
        assert!(board.readings.vcore.is_some());
    }

    #[test]
    fn dac_moves_the_regulator_output() {
        let mut dac = Ds4432::new();
        let vout = |dac: &Ds4432| tps40305_vout(dac.current(Output::Zero, 80_000.0));
        assert!((vout(&dac) - 1.502).abs() < 0.001);
        // 1.2 V: 60.5 uA sourced, code 77 with RFS = 80 kOhm.
        dac.set_register(Output::Zero, 0x80 | 77);
        assert!((vout(&dac) - 1.2).abs() < 0.005);
        // Sinking raises the output.
        dac.set_register(Output::Zero, 20);
        assert!((vout(&dac) - 1.58).abs() < 0.005);
    }
}
