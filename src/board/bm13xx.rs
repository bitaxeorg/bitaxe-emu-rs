//! The chain of BM13xx chips on the ASIC UART: the chain model of the `bm13xx-model` crate with
//! the chip model of the board's ASIC, which the board drives with its NRST line, its UART and
//! its time, and whose dies it warms.
//!
//! The chips hash far more than the host can: at each [`Chain::update`] the host computes
//! [`Chain::hash_budget`] of their hashes. At the usual ticket difficulties a nonce is then rare,
//! but a solved block header ([`Chain::add_solution`]) comes back at once when the chips get its
//! work. The hash counters advance at the rate of the chips' hash clocks while they have work.

use bm13xx_model::{Chain as Chips, Model, Stats};

/// The chip model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asic {
    Bm1397,
    Bm1366,
    Bm1368,
    Bm1370,
    Bm1373,
}

/// Operating point a chip's power is given at.
#[derive(Clone, Copy, Debug)]
pub struct PowerPoint {
    /// Core voltage of one chip, V.
    pub vcore: f32,
    /// Hash frequency, MHz.
    pub freq_mhz: f32,
    /// Power while hashing, W.
    pub hashing_w: f32,
    /// Power while powered without work, W.
    pub idle_w: f32,
}

impl Asic {
    pub fn name(self) -> &'static str {
        match self {
            Asic::Bm1397 => "BM1397",
            Asic::Bm1366 => "BM1366",
            Asic::Bm1368 => "BM1368",
            Asic::Bm1370 => "BM1370",
            Asic::Bm1373 => "BM1373",
        }
    }

    /// The chip's model.
    fn model(self) -> Box<dyn Model> {
        match self {
            Asic::Bm1397 => Box::new(bm1397::model::Bm1397),
            Asic::Bm1366 => Box::new(bm1366::model::Bm1366),
            Asic::Bm1368 => Box::new(bm1368::model::Bm1368),
            Asic::Bm1370 => Box::new(bm1370::model::Bm1370),
            Asic::Bm1373 => Box::new(bm1372::model::Bm1373),
        }
    }

    pub fn power_point(self) -> PowerPoint {
        let (vcore, freq_mhz, hashing_w, idle_w) = match self {
            Asic::Bm1397 => (1.4, 425.0, 14.0, 1.5),
            Asic::Bm1366 => (1.2, 485.0, 11.0, 1.2),
            Asic::Bm1368 => (1.166, 490.0, 14.0, 1.3),
            Asic::Bm1370 => (1.15, 525.0, 12.5, 1.5),
            Asic::Bm1373 => (1.0, 327.0, 24.0, 2.0),
        };
        PowerPoint {
            vcore,
            freq_mhz,
            hashing_w,
            idle_w,
        }
    }
}

/// The four channels of a BM1370's supply ADC read the four tiers of its core supply, in series,
/// one per hash domain.
const SUPPLY_TIERS: usize = 4;

pub struct Chain {
    asic: Asic,
    chips: Chips<Box<dyn Model>>,
    /// The hashes the host computes for the chips at each [`Chain::update`].
    pub hash_budget: u32,
    /// The mean hash clock of the first chip's small cores, MHz, at the last update.
    freq_mhz: f32,
}

impl Chain {
    /// [`Chain::new`] with the hash budget of `BITAXE_EMU_HASH_BUDGET`, when set.
    pub fn from_env(asic: Asic, count: usize) -> Self {
        let mut chain = Chain::new(asic, count);
        if let Some(budget) = std::env::var("BITAXE_EMU_HASH_BUDGET")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            chain.hash_budget = budget;
        }
        chain
    }

    /// `count` chips held in reset.
    pub fn new(asic: Asic, count: usize) -> Self {
        Chain {
            asic,
            chips: Chips::new(asic.model(), count),
            hash_budget: 2000,
            freq_mhz: 0.0,
        }
    }

    /// Holds the chips in reset (NRST low, or no core power) or releases them, as they are at
    /// power-up.
    pub fn set_reset(&mut self, reset: bool) {
        self.chips.set_nrst(!reset);
    }

    /// The chips are held in reset.
    pub fn in_reset(&self) -> bool {
        self.chips.in_reset()
    }

    /// Bytes from the controller at the board's time `now_ns`, sent at `baud` bit/s: the chips
    /// take them only at their own rate.
    pub fn receive(&mut self, now_ns: u64, baud: u32, bytes: &[u8]) {
        self.advance_to(now_ns);
        self.chips.receive_at(baud, bytes);
    }

    fn advance_to(&mut self, now_ns: u64) {
        self.chips
            .advance(now_ns.saturating_sub(self.chips.now_ns()));
    }

    /// The response bytes the controller has received by now.
    pub fn responses(&mut self) -> Vec<u8> {
        let mut bytes = vec![0; self.chips.readable()];
        let count = self.chips.read(&mut bytes);
        bytes.truncate(count);
        bytes
    }

    /// A solved block header: when the chips get its work, they return its nonce and version
    /// bits at once.
    pub fn add_solution(&mut self, header: &[u8; 80]) {
        self.chips.add_solution(header);
    }

    /// Chip `index`'s die temperature, °C.
    pub fn set_die_temperature(&mut self, index: usize, celsius: f32) {
        self.chips.set_die_temperature(index, celsius);
    }

    /// Chip `index`'s core voltage, V.
    pub fn set_core_voltage(&mut self, index: usize, volts: f32) {
        // what the other chips' channels read is not known: they read 0
        if self.asic != Asic::Bm1370 {
            return;
        }
        let tier_mv = volts * 1000.0 / SUPPLY_TIERS as f32;
        for channel in 0..SUPPLY_TIERS {
            self.chips.set_supply_voltage(index, channel, tier_mv);
        }
    }

    /// Lets the chips run up to the board's time `now_ns`, and hash [`Chain::hash_budget`]
    /// hashes of their work.
    pub fn update(&mut self, now_ns: u64) {
        self.advance_to(now_ns);
        self.chips.search(self.hash_budget);
        let small_cores = self.chips.model().small_core_count().max(1);
        self.freq_mhz = self.chips.chip_hashrate(0) as f32 / small_cores as f32 / 1e6;
    }

    /// The mean hash clock of the first chip's small cores, MHz.
    pub fn frequency_mhz(&self) -> f32 {
        self.freq_mhz
    }

    /// A chip has work.
    pub fn hashing(&self) -> bool {
        (0..self.chips.len()).any(|index| self.chips.hashing(index))
    }

    /// The jobs received, the hashes computed, the nonces returned, and what was dropped.
    pub fn stats(&self) -> Stats {
        self.chips.stats()
    }
}

#[cfg(test)]
mod tests {
    use bm13xx_protocol::command::{Command, Destination};

    use super::*;

    const MS: u64 = 1_000_000;

    fn read_all(chain: &mut Chain, now_ns: &mut u64) -> Vec<u8> {
        *now_ns += 50 * MS;
        chain.update(*now_ns);
        chain.responses()
    }

    #[test]
    fn every_asic_answers_its_chip_id() {
        for (asic, id) in [
            (Asic::Bm1397, [0x13, 0x97]),
            (Asic::Bm1366, [0x13, 0x66]),
            (Asic::Bm1368, [0x13, 0x68]),
            (Asic::Bm1370, [0x13, 0x70]),
            (Asic::Bm1373, [0x13, 0x73]),
        ] {
            let mut chain = Chain::new(asic, 3);
            let mut now = 0;
            chain.set_reset(false);
            chain.receive(
                0,
                chain.chips.baudrate(),
                &Command::read_reg(0x00, Destination::All),
            );
            let r = read_all(&mut chain, &mut now);
            assert_eq!(r.len(), 27, "{}", asic.name());
            for frame in r.chunks(9) {
                assert_eq!(frame[..4], [0xAA, 0x55, id[0], id[1]], "{}", asic.name());
            }
        }
    }

    #[test]
    fn bytes_at_another_rate_are_not_heard() {
        let mut chain = Chain::new(Asic::Bm1370, 1);
        let mut now = 0;
        chain.set_reset(false);
        chain.receive(0, 1_000_000, &Command::read_reg(0x00, Destination::All));
        assert!(read_all(&mut chain, &mut now).is_empty());
        assert_eq!(chain.stats().dropped_bytes, 7);
    }

    #[test]
    fn reset_holds_the_chips_silent() {
        let mut chain = Chain::new(Asic::Bm1366, 1);
        let mut now = 0;
        assert!(chain.in_reset());
        chain.receive(
            0,
            chain.chips.baudrate(),
            &Command::read_reg(0x00, Destination::All),
        );
        assert!(read_all(&mut chain, &mut now).is_empty());
        chain.set_reset(false);
        assert!(!chain.in_reset());
        assert!(!chain.hashing());
    }
}
