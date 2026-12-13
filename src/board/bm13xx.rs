//! A chain of BM13xx chips on the ASIC UART: command and job frames from the
//! controller, register and nonce responses back.
//!
//! The chips answer CHIP_ID enumeration, address assignment and register reads
//! and writes, and accept jobs. Nonces are searched on the host at the
//! difficulty of TICKET_MASK within a small hash budget per call of
//! [`Chain::update`], which is far below what a real chip hashes: at the usual
//! ticket difficulties a nonce is rare. Jobs made of midstates (BM1397) keep the
//! chips working (their power) but are not hashed.
//!
//! Given a solved block header ([`Chain::solution`]), the chips return its nonce
//! and version bits at once when they get its work, once.
//!
//! While a chip has work, its hash counters (one per domain and their total)
//! advance at the rate of its PLL frequency and small cores, one count per 2^32
//! hashes, as a healthy chip's do. The BM1397 has no such counters: it reports
//! its hashrate in HASH_RATE instead, in hashes per second / 2^20.

use std::collections::{BTreeMap, HashSet, VecDeque};

use sha2::{Digest, Sha256};

const CHIP_ID: u8 = 0x00;
const PLL0_PARAMETER: u8 = 0x08;
const TICKET_MASK: u8 = 0x14;
/// Hash counter of each domain, in domain order.
const DOMAIN_COUNTERS: [u8; 8] = [0x88, 0x89, 0x8a, 0x8b, 0xac, 0xad, 0xae, 0xaf];
/// Sum of the domain counters.
const TOTAL_COUNTER: u8 = 0x8c;
/// Hashrate of a BM1397, hashes per second / 2^20.
const HASH_RATE: u8 = 0x04;
const VERSION_ROLLING: u8 = 0xa4;
/// Hashes per count of the hash counters.
const HASHES_PER_COUNT: f64 = 4_294_967_296.0;

const CMD_JOB: u8 = 0x21;
const CMD_SET_ADDR: u8 = 0x00;
const CMD_WRITE_REG: u8 = 0x01;
const CMD_READ_REG: u8 = 0x02;
const CMD_INACTIVE: u8 = 0x03;
const BROADCAST: u8 = 0x10;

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

    pub fn chip_id(self) -> u16 {
        match self {
            Asic::Bm1397 => 0x1397,
            Asic::Bm1366 => 0x1366,
            Asic::Bm1368 => 0x1368,
            Asic::Bm1370 => 0x1370,
            Asic::Bm1373 => 0x1373,
        }
    }

    /// The CORE_NUM byte of the chip identification register.
    fn core_num(self) -> u8 {
        match self {
            Asic::Bm1397 => 0x18,
            _ => 0x00,
        }
    }

    /// Jobs carry midstates instead of the block header.
    fn midstate_jobs(self) -> bool {
        self == Asic::Bm1397
    }

    /// The PLL POSTDIV fields hold the dividers themselves (the later chips hold the
    /// dividers minus one).
    fn plain_post_div(self) -> bool {
        self == Asic::Bm1397
    }

    /// Hashes per clock cycle.
    fn small_cores(self) -> f64 {
        match self {
            Asic::Bm1397 => 672.0,
            Asic::Bm1366 => 894.0,
            Asic::Bm1368 => 1276.0,
            Asic::Bm1370 => 2040.0,
            Asic::Bm1373 => 6900.0,
        }
    }

    /// Bits of the small core ID in a nonce response's job byte, under the job ID
    /// (log2 of the small cores per core).
    fn small_core_bits(self) -> u32 {
        match self {
            Asic::Bm1397 => 2,
            Asic::Bm1366 => 3,
            Asic::Bm1368 | Asic::Bm1370 | Asic::Bm1373 => 4,
        }
    }

    /// Hash domains, each with its counter (the BM1397 has none).
    fn domains(self) -> usize {
        match self {
            Asic::Bm1397 => 0,
            Asic::Bm1373 => 8,
            _ => 4,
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

/// CRC-5 of the chips (polynomial 0x05, initial value 0x1f, MSB first).
pub fn crc5(data: &[u8]) -> u8 {
    let mut crc: u8 = 0x1f;
    for &byte in data {
        for bit in (0..8).rev() {
            let inp = (byte >> bit) & 1;
            let top = (crc >> 4) & 1;
            crc = (crc << 1) & 0x1f;
            if inp ^ top != 0 {
                crc ^= 0x05;
            }
        }
    }
    crc
}

/// CRC-16/CCITT-FALSE of the job frames.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Sets the CRC bits of the last byte of a response so that the CRC of the
/// frame after the preamble is zero.
fn seal(frame: &mut [u8]) {
    let last = frame.len() - 1;
    let flags = frame[last] & 0xe0;
    for c in 0..0x20 {
        frame[last] = flags | c;
        if crc5(&frame[2..]) == 0 {
            return;
        }
    }
}

/// The zero bits a double SHA-256 `hash` (a little-endian number) has beyond
/// the 32 of difficulty 1 and those of `difficulty`, a power of two.
fn extra_zero_bits(hash: &[u8; 32], difficulty: u64) -> u32 {
    let mut zeros = 0;
    for &b in hash.iter().rev() {
        zeros += b.leading_zeros();
        if b != 0 {
            break;
        }
    }
    zeros.saturating_sub(32 + difficulty.max(1).ilog2())
}

struct Job {
    header: [u8; 80],
    next_nonce: u64,
    /// The solved header of this work, its nonce not returned yet.
    solution: Option<[u8; 80]>,
}

struct Chip {
    addr: u8,
    /// The chip took an address since the chain went inactive.
    addressed: bool,
    regs: BTreeMap<u8, u32>,
    /// Fraction of a count of each domain counter not added yet.
    count_frac: f64,
}

impl Chip {
    /// Hash frequency in MHz (25 MHz reference and PLL0). With `plain_post_div` the
    /// POSTDIV fields hold the dividers, else the dividers minus one.
    fn frequency_mhz(&self, plain_post_div: bool) -> f64 {
        let v = self.regs.get(&PLL0_PARAMETER).copied().unwrap_or(0);
        let fbdiv = f64::from((v >> 16) & 0xfff);
        let refdiv = f64::from((v >> 8) & 0x3f).max(1.0);
        let extra = u32::from(!plain_post_div);
        let post1 = f64::from(((v >> 4) & 7) + extra).max(1.0);
        let post2 = f64::from((v & 7) + extra).max(1.0);
        25.0 * fbdiv / (refdiv * post1 * post2)
    }
}

pub struct Chain {
    pub asic: Asic,
    chips: Vec<Chip>,
    rx: Vec<u8>,
    /// Bytes for the controller.
    pub tx: VecDeque<u8>,
    jobs: BTreeMap<u8, Job>,
    current_job: Option<u8>,
    /// The chips received a job since their reset.
    has_work: bool,
    /// Chips held in reset (NRST low, or no core power).
    pub in_reset: bool,
    /// Hashes tried per [`Chain::update`].
    pub hash_budget: u64,
    pub hashes: u64,
    pub nonces_found: u64,
    pub jobs_received: u64,
    /// A solved block header: when the chips get its work, they return its
    /// nonce and version bits at once instead of searching for them.
    pub solution: Option<[u8; 80]>,
    /// The headers of the work whose solution was returned, so that the same
    /// work sent again finds nothing.
    solved: HashSet<[u8; 80]>,
    /// Time of the last [`Chain::update`], s.
    last_update: Option<f64>,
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

    pub fn new(asic: Asic, count: usize) -> Self {
        let mut chain = Chain {
            asic,
            chips: Vec::new(),
            rx: Vec::new(),
            tx: VecDeque::new(),
            jobs: BTreeMap::new(),
            current_job: None,
            has_work: false,
            in_reset: true,
            hash_budget: 2000,
            hashes: 0,
            nonces_found: 0,
            jobs_received: 0,
            solution: None,
            solved: HashSet::new(),
            last_update: None,
        };
        chain.chips = (0..count).map(|_| chain.reset_chip()).collect();
        chain
    }

    fn reset_chip(&self) -> Chip {
        let mut regs = BTreeMap::new();
        regs.insert(
            CHIP_ID,
            (u32::from(self.asic.chip_id()) << 16) | (u32::from(self.asic.core_num()) << 8),
        );
        regs.insert(PLL0_PARAMETER, 0xc054_0165);
        regs.insert(TICKET_MASK, 0);
        Chip {
            addr: 0,
            addressed: false,
            regs,
            count_frac: 0.0,
        }
    }

    /// Holds the chips in reset or releases them.
    pub fn set_reset(&mut self, reset: bool) {
        if reset && !self.in_reset {
            let fresh: Vec<Chip> = (0..self.chips.len()).map(|_| self.reset_chip()).collect();
            self.chips = fresh;
            self.jobs.clear();
            self.current_job = None;
            self.has_work = false;
            self.rx.clear();
        }
        self.in_reset = reset;
    }

    /// Hash frequency of the first chip, in MHz (25 MHz reference and PLL0).
    pub fn frequency_mhz(&self) -> f32 {
        let plain = self.asic.plain_post_div();
        self.chips
            .first()
            .map_or(0.0, |c| c.frequency_mhz(plain) as f32)
    }

    /// Responses carry the version bits (11 bytes) once version rolling is on.
    fn long_frames(&self) -> bool {
        self.chips
            .first()
            .is_some_and(|c| c.regs.get(&VERSION_ROLLING).copied().unwrap_or(0) & (1 << 31) != 0)
    }

    /// The version bits the chips roll: none until version rolling is on.
    fn version_mask(&self) -> u32 {
        let reg = self
            .chips
            .first()
            .and_then(|c| c.regs.get(&VERSION_ROLLING).copied())
            .unwrap_or(0);
        if reg & (1 << 31) != 0 {
            (reg & 0xffff) << 13
        } else {
            0
        }
    }

    /// The chips have work.
    pub fn hashing(&self) -> bool {
        !self.in_reset && self.has_work
    }

    /// Bytes from the controller.
    pub fn receive(&mut self, bytes: &[u8]) {
        if self.in_reset {
            return;
        }
        self.rx.extend_from_slice(bytes);
        self.parse();
    }

    fn parse(&mut self) {
        loop {
            let Some(start) = self.rx.windows(2).position(|w| w == [0x55, 0xaa]) else {
                let keep = usize::from(self.rx.last() == Some(&0x55));
                self.rx.drain(..self.rx.len() - keep);
                return;
            };
            self.rx.drain(..start);
            if self.rx.len() < 4 {
                return;
            }
            let header = self.rx[2];
            let len = usize::from(self.rx[3]);
            // A header job is 88 bytes. Its length byte counts the bytes after the
            // preamble (86), or leaves out the two hashes as well (54).
            let total = match header {
                CMD_JOB if self.asic.midstate_jobs() => len + 2,
                CMD_JOB if len >= 86 => len + 2,
                CMD_JOB => len + 34,
                _ => len + 2,
            };
            if total < 7 {
                self.rx.drain(..2);
                continue;
            }
            if self.rx.len() < total {
                return;
            }
            let frame: Vec<u8> = self.rx.drain(..total).collect();
            self.frame(&frame);
        }
    }

    fn frame(&mut self, f: &[u8]) {
        let header = f[2];
        if header == CMD_JOB {
            let crc_ok =
                crc16(&f[2..f.len() - 2]) == u16::from_be_bytes([f[f.len() - 2], f[f.len() - 1]]);
            if crc_ok && self.asic.midstate_jobs() {
                self.jobs_received += 1;
                self.has_work = true;
            } else if crc_ok && f.len() == 88 {
                self.job(f);
            }
            return;
        }
        // A command ends with the CRC-5 of the bytes after the preamble.
        if crc5(&f[2..f.len() - 1]) != f[f.len() - 1] & 0x1f {
            return;
        }
        let broadcast = header & BROADCAST != 0;
        let addr = f[4];
        let reg = f[5];
        match header & 0x0f {
            CMD_INACTIVE => {
                for chip in &mut self.chips {
                    chip.addressed = false;
                }
            }
            CMD_SET_ADDR => {
                // The first chip of the chain without an address takes it.
                if let Some(chip) = self.chips.iter_mut().find(|c| !c.addressed) {
                    chip.addr = addr;
                    chip.addressed = true;
                    let id = chip.regs.get(&CHIP_ID).copied().unwrap_or(0);
                    chip.regs.insert(CHIP_ID, (id & !0xff) | u32::from(addr));
                }
            }
            CMD_WRITE_REG if f.len() >= 11 => {
                let value = u32::from_be_bytes([f[6], f[7], f[8], f[9]]);
                for chip in self
                    .chips
                    .iter_mut()
                    .filter(|c| broadcast || c.addr == addr)
                {
                    if reg != CHIP_ID {
                        chip.regs.insert(reg, value);
                    }
                }
            }
            CMD_READ_REG => {
                let long = self.long_frames();
                let replies: Vec<(u8, u32)> = self
                    .chips
                    .iter()
                    .filter(|c| broadcast || c.addr == addr)
                    .map(|c| (c.addr, c.regs.get(&reg).copied().unwrap_or(0)))
                    .collect();
                for (chip_addr, value) in replies {
                    let mut r = vec![0xaa, 0x55, 0, 0, 0, 0, chip_addr, reg, 0];
                    if long {
                        r.extend([0, 0]);
                    }
                    r[2..6].copy_from_slice(&value.to_be_bytes());
                    seal(&mut r);
                    self.tx.extend(r);
                }
            }
            _ => {}
        }
    }

    fn job(&mut self, f: &[u8]) {
        let job_id = f[4] >> 3;
        let nbits = &f[10..14];
        let ntime = &f[14..18];
        let mut header = [0u8; 80];
        header[0..4].copy_from_slice(&f[82..86]);
        // The frame holds each hash with its eight 32-bit words in reverse order, the
        // bytes of each word unchanged.
        for k in 0..8 {
            let w = (7 - k) * 4;
            header[4 + k * 4..8 + k * 4].copy_from_slice(&f[50 + w..54 + w]);
            header[36 + k * 4..40 + k * 4].copy_from_slice(&f[18 + w..22 + w]);
        }
        header[68..72].copy_from_slice(ntime);
        header[72..76].copy_from_slice(nbits);
        // The work of the solved header, the version outside the rolled bits
        // included, and not solved already.
        let mask = self.version_mask();
        let version = |h: &[u8; 80]| u32::from_le_bytes(h[0..4].try_into().unwrap()) & !mask;
        let solution = self.solution.filter(|s| {
            s[4..76] == header[4..76]
                && version(s) == version(&header)
                && !self.solved.contains(&header)
        });
        self.jobs.insert(
            job_id,
            Job {
                header,
                next_nonce: 0,
                solution,
            },
        );
        self.current_job = Some(job_id);
        self.has_work = true;
        self.jobs_received += 1;
    }

    /// Advances the hash counters to `now` (seconds) and searches nonces of the
    /// current job within the hash budget.
    pub fn update(&mut self, now: f64) {
        let dt = self.last_update.map_or(0.0, |t| (now - t).max(0.0));
        self.last_update = Some(now);
        if !self.hashing() {
            return;
        }
        self.count(dt);
        let Some(id) = self.current_job else { return };
        let mask = self.chips[0].regs.get(&TICKET_MASK).copied().unwrap_or(0);
        // The ticket mask holds the difficulty - 1, bytes bit-reversed.
        let difficulty =
            u64::from(u32::from_be_bytes(mask.to_le_bytes().map(u8::reverse_bits))) + 1;
        let Some(job) = self.jobs.get_mut(&id) else {
            return;
        };
        // The solved header's work: its nonce at once.
        if let Some(solved) = job.solution.take() {
            self.solved.insert(job.header);
            let nonce = u32::from_le_bytes(solved[76..80].try_into().unwrap());
            let version = u32::from_le_bytes(solved[0..4].try_into().unwrap());
            let hash: [u8; 32] = Sha256::digest(Sha256::digest(solved)).into();
            let extra = extra_zero_bits(&hash, difficulty);
            let response = self.nonce_response(id, nonce, version & self.version_mask(), extra);
            self.tx.extend(response);
            self.nonces_found += 1;
            self.hashes += self.hash_budget;
            return;
        }
        let mut found = Vec::new();
        for _ in 0..self.hash_budget {
            if job.next_nonce >= 1 << 32 {
                break;
            }
            let nonce = job.next_nonce as u32;
            job.next_nonce += 1;
            let mut h = job.header;
            h[76..80].copy_from_slice(&nonce.to_le_bytes());
            let hash: [u8; 32] = Sha256::digest(Sha256::digest(h)).into();
            // Difficulty of the hash: 2^224 / hash (little-endian 256-bit number).
            let top = u64::from_le_bytes(hash[24..32].try_into().unwrap());
            if top == 0 || (u64::MAX / top) >> 32 >= difficulty {
                found.push((nonce, extra_zero_bits(&hash, difficulty)));
            }
        }
        self.hashes += self.hash_budget;
        for (nonce, extra) in found {
            self.tx.extend(self.nonce_response(id, nonce, 0, extra));
            self.nonces_found += 1;
        }
    }

    /// The response of a nonce of job `id`. Once version rolling is on, bytes 6
    /// and 7 (big-endian) hold, from the low bits up, the small core ID (0
    /// here), the 5-bit job ID and the zero bits the hash has beyond those of
    /// the ticket mask, and bytes 8 and 9 (big-endian) the rolled version bits
    /// from bit 13; else byte 7 holds the job ID above the small core ID.
    fn nonce_response(
        &self,
        id: u8,
        nonce: u32,
        version_bits: u32,
        extra_zero_bits: u32,
    ) -> Vec<u8> {
        let sb = self.asic.small_core_bits();
        let mut r = if self.long_frames() {
            vec![0xaa, 0x55, 0, 0, 0, 0, 0, 0, 0, 0, 0x80]
        } else {
            vec![0xaa, 0x55, 0, 0, 0, 0, 0, 0, 0x80]
        };
        r[2..6].copy_from_slice(&nonce.to_le_bytes());
        if r.len() == 11 {
            let extra = extra_zero_bits.min((1 << (16 - (sb + 5))) - 1);
            let field = (extra << (sb + 5)) | (u32::from(id & 0x1f) << sb);
            r[6..8].copy_from_slice(&(field as u16).to_be_bytes());
            r[8..10].copy_from_slice(&((version_bits >> 13) as u16).to_be_bytes());
        } else {
            r[7] = (u16::from(id) << sb) as u8;
        }
        seal(&mut r);
        r
    }

    /// Adds `dt` seconds of hashing to the counters of every chip (sets the hashrate
    /// register of a BM1397).
    fn count(&mut self, dt: f64) {
        let domains = self.asic.domains();
        if domains == 0 {
            if self.asic == Asic::Bm1397 {
                let plain = self.asic.plain_post_div();
                let per_mhz = self.asic.small_cores() * 1e6 / f64::from(1u32 << 20);
                for chip in &mut self.chips {
                    let rate = (chip.frequency_mhz(plain) * per_mhz) as u32 & 0x7fff_ffff;
                    chip.regs.insert(HASH_RATE, rate);
                }
            }
            return;
        }
        let per_mhz = self.asic.small_cores() * 1e6 / domains as f64 / HASHES_PER_COUNT;
        let plain = self.asic.plain_post_div();
        for chip in &mut self.chips {
            chip.count_frac += chip.frequency_mhz(plain) * per_mhz * dt;
            let whole = chip.count_frac.floor();
            chip.count_frac -= whole;
            let n = whole as u32;
            if n == 0 {
                continue;
            }
            for reg in &DOMAIN_COUNTERS[..domains] {
                let v = chip.regs.entry(*reg).or_insert(0);
                *v = v.wrapping_add(n);
            }
            let total = chip.regs.entry(TOTAL_COUNTER).or_insert(0);
            *total = total.wrapping_add(n.wrapping_mul(domains as u32));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(header: u8, addr: u8, reg: u8, value: Option<u32>) -> Vec<u8> {
        let mut f = vec![0x55, 0xaa, header, 0, addr, reg];
        if let Some(v) = value {
            f.extend(v.to_be_bytes());
        }
        f[3] = (f.len() - 2 + 1) as u8;
        let crc = crc5(&f[2..]);
        f.push(crc);
        f
    }

    #[test]
    fn crcs_match_the_protocol() {
        // Command::chain_inactive() and Command::read_reg(0, All) of bm13xx-protocol.
        assert_eq!(crc5(&[0x53, 0x05, 0x00, 0x00]), 0x03);
        assert_eq!(crc5(&[0x52, 0x05, 0x00, 0x00]), 0x0a);
        assert_eq!(crc5(&[0x40, 0x05, 0x08, 0x00]), 0x07);
        assert_eq!(crc16(b"123456789"), 0x29b1);
    }

    #[test]
    fn enumerates_one_chip() {
        let mut chain = Chain::new(Asic::Bm1370, 1);
        chain.set_reset(false);
        chain.receive(&[0x55, 0xaa, 0x52, 0x05, 0x00, 0x00, 0x0a]);
        let r: Vec<u8> = chain.tx.drain(..).collect();
        assert_eq!(&r[..8], &[0xaa, 0x55, 0x13, 0x70, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(crc5(&r[2..]), 0);
    }

    #[test]
    fn addresses_every_chip_of_a_chain() {
        let mut chain = Chain::new(Asic::Bm1366, 6);
        chain.set_reset(false);
        chain.receive(&command(0x52, 0, CHIP_ID, None));
        assert_eq!(chain.tx.len(), 6 * 9);
        chain.tx.clear();
        chain.receive(&command(0x53, 0, 0, None));
        for i in 0..6u8 {
            chain.receive(&command(0x40, i * 0x2a, 0, None));
        }
        chain.receive(&command(0x52, 0, CHIP_ID, None));
        let r: Vec<u8> = chain.tx.drain(..).collect();
        let addrs: Vec<u8> = r.chunks(9).map(|f| f[6]).collect();
        assert_eq!(addrs, [0x00, 0x2a, 0x54, 0x7e, 0xa8, 0xd2]);
        assert!(r.chunks(9).all(|f| f[2..4] == [0x13, 0x66]));
        // A register write to one chip leaves the others.
        chain.receive(&command(0x41, 0x54, TICKET_MASK, Some(0xff)));
        chain.receive(&command(0x52, 0, TICKET_MASK, None));
        let r: Vec<u8> = chain.tx.drain(..).collect();
        let values: Vec<u8> = r.chunks(9).map(|f| f[5]).collect();
        assert_eq!(values, [0, 0, 0xff, 0, 0, 0]);
    }

    fn read(chain: &mut Chain, reg: u8) -> u32 {
        chain.tx.clear();
        chain.receive(&command(0x52, 0, reg, None));
        let r: Vec<u8> = chain.tx.drain(..).collect();
        u32::from_be_bytes(r[2..6].try_into().unwrap())
    }

    #[test]
    fn hash_counters_follow_the_frequency_while_hashing() {
        let mut chain = Chain::new(Asic::Bm1370, 1);
        chain.set_reset(false);
        // 525 MHz: FBDIV 168, REFDIV 2, POSTDIV1 4, POSTDIV2 1.
        chain.receive(&command(0x51, 0, PLL0_PARAMETER, Some(0x40a8_0230)));
        chain.update(0.0);
        chain.update(10.0);
        assert_eq!(read(&mut chain, 0x88), 0, "no work, no hashing");
        chain.jobs.insert(
            0,
            Job {
                header: [0; 80],
                next_nonce: 0,
                solution: None,
            },
        );
        chain.current_job = Some(0);
        chain.has_work = true;
        chain.update(20.0);
        // 525e6 × 2040 / 4 / 2^32 per second, for 10 s.
        let per_domain = 623;
        for reg in [0x88, 0x89, 0x8a, 0x8b] {
            assert_eq!(read(&mut chain, reg), per_domain);
        }
        assert_eq!(read(&mut chain, 0x8c), 4 * per_domain);
        assert_eq!(read(&mut chain, 0xac), 0, "four domains only");
        // A write clears a counter.
        chain.receive(&command(0x51, 0, 0x88, Some(0)));
        assert_eq!(read(&mut chain, 0x88), 0);
    }

    #[test]
    fn midstate_jobs_keep_the_chips_working() {
        let mut chain = Chain::new(Asic::Bm1397, 1);
        chain.set_reset(false);
        assert!(!chain.hashing());
        // A job frame: header, length (the bytes after the preamble), payload, CRC-16.
        let mut job = vec![0x55, 0xaa, CMD_JOB, 0x36];
        job.resize(0x36, 0);
        let crc = crc16(&job[2..]);
        job.extend(crc.to_be_bytes());
        chain.receive(&job);
        assert_eq!(chain.jobs_received, 1);
        assert!(chain.hashing());
        chain.set_reset(true);
        chain.set_reset(false);
        assert!(!chain.hashing());
    }

    #[test]
    fn bm1397_post_dividers_are_plain() {
        // FBDIV 68, REFDIV 2, POSTDIV fields 2 and 1.
        let pll = 0x4044_0221;
        let mut max = Chain::new(Asic::Bm1397, 1);
        max.set_reset(false);
        max.receive(&command(0x51, 0, PLL0_PARAMETER, Some(pll)));
        // 25 × 68 / (2 × 2 × 1)
        assert_eq!(max.frequency_mhz(), 425.0);
        let mut ultra = Chain::new(Asic::Bm1366, 1);
        ultra.set_reset(false);
        ultra.receive(&command(0x51, 0, PLL0_PARAMETER, Some(pll)));
        // 25 × 68 / (2 × 3 × 2)
        assert!((ultra.frequency_mhz() - 141.667).abs() < 0.01);
    }

    #[test]
    fn bm1397_reports_its_hashrate() {
        let mut chain = Chain::new(Asic::Bm1397, 1);
        chain.set_reset(false);
        // 425 MHz
        chain.receive(&command(0x51, 0, PLL0_PARAMETER, Some(0x4044_0221)));
        chain.update(0.0);
        assert_eq!(read(&mut chain, HASH_RATE), 0, "no work, no hashrate");
        chain.has_work = true;
        chain.update(1.0);
        // 425 MHz × 672 small cores / 2^20
        assert_eq!(read(&mut chain, HASH_RATE), 272_369);
    }

    const GENESIS_NONCE: u32 = 2_083_236_893;

    /// The genesis block header.
    fn genesis() -> [u8; 80] {
        let mut h = [0u8; 80];
        h[0] = 1;
        h[36..68].copy_from_slice(&[
            0x3b, 0xa3, 0xed, 0xfd, 0x7a, 0x7b, 0x12, 0xb2, 0x7a, 0xc7, 0x2c, 0x3e, 0x67, 0x76,
            0x8f, 0x61, 0x7f, 0xc8, 0x1b, 0xc3, 0x88, 0x8a, 0x51, 0x32, 0x3a, 0x9f, 0xb8, 0xaa,
            0x4b, 0x1e, 0x5e, 0x4a,
        ]);
        h[68..72].copy_from_slice(&1_231_006_505u32.to_le_bytes());
        h[72..76].copy_from_slice(&0x1d00_ffffu32.to_le_bytes());
        h[76..80].copy_from_slice(&GENESIS_NONCE.to_le_bytes());
        h
    }

    /// The job frame of `header`: each hash with its 32-bit words in reverse order.
    fn job_frame(job_byte: u8, header: &[u8; 80]) -> Vec<u8> {
        let words_reversed =
            |h: &[u8]| -> Vec<u8> { h.chunks(4).rev().flatten().copied().collect() };
        let mut f = vec![0x55, 0xaa, CMD_JOB, 0x56, job_byte, 0x01, 0, 0, 0, 0];
        f.extend(&header[72..76]);
        f.extend(&header[68..72]);
        f.extend(words_reversed(&header[36..68]));
        f.extend(words_reversed(&header[4..36]));
        f.extend(&header[0..4]);
        let crc = crc16(&f[2..]);
        f.extend(crc.to_be_bytes());
        f
    }

    #[test]
    fn job_frames_rebuild_the_block_header() {
        let mut chain = Chain::new(Asic::Bm1370, 1);
        chain.set_reset(false);
        chain.receive(&job_frame(0x18, &genesis()));
        assert_eq!(chain.jobs[&3].header[..76], genesis()[..76]);

        // The example of bm13xx-protocol's `Command::job_header`: job 21, version
        // 0x2000_0000, nbits 0x1704_2450, ntime 0x6570_de83, and the hashes in display order.
        let merkle_root = [
            0x74, 0x75, 0x19, 0x2d, 0x46, 0x21, 0x63, 0x66, 0x7e, 0x7a, 0x71, 0xb8, 0x35, 0xec,
            0x83, 0xfe, 0xa4, 0xf3, 0x96, 0xc0, 0xda, 0x86, 0xd8, 0xc0, 0x2e, 0x70, 0x0e, 0xa8,
            0x71, 0x96, 0xe9, 0xed,
        ];
        let prev_hash = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x86, 0xff, 0x0e, 0xa5,
            0xa4, 0x5b, 0xfc, 0x00, 0xd3, 0x55, 0x56, 0xd5, 0x0e, 0xae, 0x1a, 0xd8, 0x76, 0xd7,
            0x1f, 0x99, 0xe1, 0x38,
        ];
        chain.receive(&[
            0x55, 0xaa, 0x21, 0x36, 0xa8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x50, 0x24, 0x04, 0x17,
            0x83, 0xde, 0x70, 0x65, 0x2d, 0x19, 0x75, 0x74, 0x66, 0x63, 0x21, 0x46, 0xb8, 0x71,
            0x7a, 0x7e, 0xfe, 0x83, 0xec, 0x35, 0xc0, 0x96, 0xf3, 0xa4, 0xc0, 0xd8, 0x86, 0xda,
            0xa8, 0x0e, 0x70, 0x2e, 0xed, 0xe9, 0x96, 0x71, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0xff, 0x86, 0x02, 0x00, 0x5b, 0xa4, 0xa5, 0x0e, 0x55, 0xd3, 0x00, 0xfc,
            0xae, 0x0e, 0xd5, 0x56, 0xd7, 0x76, 0xd8, 0x1a, 0x38, 0xe1, 0x99, 0x1f, 0x00, 0x00,
            0x00, 0x20, 0x30, 0xb9,
        ]);
        let h = chain.jobs[&21].header;
        assert_eq!(h[0..4], 0x2000_0000u32.to_le_bytes());
        assert!(h[4..36].iter().eq(prev_hash.iter().rev()));
        assert!(h[36..68].iter().eq(merkle_root.iter().rev()));
        assert_eq!(h[68..72], 0x6570_de83u32.to_le_bytes());
        assert_eq!(h[72..76], 0x1704_2450u32.to_le_bytes());
    }

    #[test]
    fn found_nonces_name_their_job() {
        // The controller reads the job byte back as `(b & mask) >> shift`: the job ID
        // sits above 3 small core bits on the BM1366, above 4 on the later chips.
        for (asic, mask, shift) in [
            (Asic::Bm1366, 0xf8, 0),
            (Asic::Bm1368, 0xf0, 1),
            (Asic::Bm1370, 0xf0, 1),
            (Asic::Bm1373, 0xf0, 1),
        ] {
            for job_byte in [0x08u8, 0x18, 0x78, 0x88, 0xf8] {
                let mut chain = Chain::new(asic, 1);
                chain.set_reset(false);
                chain.receive(&command(0x51, 0, VERSION_ROLLING, Some(0x8000_ffff)));
                chain.receive(&job_frame(job_byte, &genesis()));
                let job = chain.jobs.get_mut(&(job_byte >> 3)).unwrap();
                job.next_nonce = u64::from(GENESIS_NONCE) - 8;
                chain.hash_budget = 16;
                chain.update(0.0);
                let r: Vec<u8> = chain.tx.drain(..).collect();
                let what = format!("{} job {job_byte:#04x}", asic.name());
                assert_eq!(r.len(), 11, "{what}: one nonce, with the version bits");
                assert_eq!(crc5(&r[2..]), 0, "{what}");
                assert_eq!(
                    u32::from_le_bytes(r[2..6].try_into().unwrap()),
                    GENESIS_NONCE,
                    "{what}"
                );
                // Byte 7 alone holds the job IDs below 16 above 4 small core bits.
                if job_byte < 0x80 || shift == 0 {
                    assert_eq!((r[7] & mask) >> shift, job_byte, "{what}");
                }
                // Bytes 6 and 7: the 5-bit job ID above the small core ID, then
                // the zero bits beyond the ticket mask's: the genesis hash has
                // 43, 11 more than difficulty 1.
                let b67 = u16::from_be_bytes([r[6], r[7]]);
                let sb = asic.small_core_bits();
                assert_eq!(((b67 >> sb) & 0x1f) << 3, u16::from(job_byte), "{what}");
                assert_eq!(b67 >> (sb + 5), 11, "{what}");
            }
        }
    }

    #[test]
    fn the_solved_header_returns_its_nonce_at_once() {
        // The solution rolls version bits 13 to 15; the work comes without them.
        let mut solved = genesis();
        solved[0..4].copy_from_slice(&0x0000_e001u32.to_le_bytes());
        let mut work = genesis();
        work[76..80].fill(0);
        let mut chain = Chain::new(Asic::Bm1370, 1);
        chain.solution = Some(solved);
        chain.hash_budget = 1;
        chain.set_reset(false);
        chain.receive(&command(0x51, 0, VERSION_ROLLING, Some(0x8000_ffff)));
        chain.receive(&job_frame(0x18, &work));
        chain.update(0.0);
        let r: Vec<u8> = chain.tx.drain(..).collect();
        assert_eq!(r.len(), 11);
        assert_eq!(crc5(&r[2..]), 0);
        assert_eq!(
            u32::from_le_bytes(r[2..6].try_into().unwrap()),
            GENESIS_NONCE
        );
        assert_eq!(u16::from_be_bytes([r[8], r[9]]), 0b111, "bits 13 to 15");
        // Once only, even when the same work comes again.
        chain.update(0.1);
        chain.receive(&job_frame(0x20, &work));
        chain.update(0.2);
        assert!(chain.tx.is_empty());
        // Other work, here another version outside the rolled bits, is searched.
        let mut other = work;
        other[0] = 2;
        let mut chain = Chain::new(Asic::Bm1370, 1);
        chain.solution = Some(solved);
        chain.hash_budget = 1;
        chain.set_reset(false);
        chain.receive(&command(0x51, 0, VERSION_ROLLING, Some(0x8000_ffff)));
        chain.receive(&job_frame(0x18, &other));
        chain.update(0.0);
        assert!(chain.tx.is_empty());
    }
}
