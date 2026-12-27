//! The transfers of one part of the I2C bus, as lines of the log: what a firmware writes to a
//! regulator, to compare with another's.

use std::fmt::Write;
use std::sync::{Arc, Mutex};

use esp32s3_rax::devices::i2c::I2cDevice;

/// The log of the part `BITAXE_EMU_I2C_LOG` names: `<address>[:all]`, the 7-bit address in hex,
/// with or without `0x`; its writes only, or its reads too with `:all`.
#[derive(Clone, Default)]
pub struct I2cLog {
    part: Option<(u8, bool)>,
    lines: Arc<Mutex<Vec<String>>>,
}

impl I2cLog {
    pub fn from_env() -> Self {
        let setting = std::env::var("BITAXE_EMU_I2C_LOG").unwrap_or_default();
        I2cLog {
            part: parse(&setting),
            ..Self::default()
        }
    }

    /// `part` at `address`, its transfers logged if it is the part to log.
    pub fn on_bus(&self, address: u8, part: Box<dyn I2cDevice>) -> Box<dyn I2cDevice> {
        match self.part {
            Some((logged, reads)) if logged == address => Box::new(Logged {
                part,
                address,
                reads,
                lines: self.lines.clone(),
                written: Vec::new(),
                read: Vec::new(),
                refused: false,
            }),
            _ => part,
        }
    }

    /// The lines since the last call, oldest first.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.lines.lock().unwrap())
    }
}

fn parse(setting: &str) -> Option<(u8, bool)> {
    let (address, reads) = match setting.split_once(':') {
        Some((address, what)) => (address, what == "all"),
        None => (setting, false),
    };
    let address = u8::from_str_radix(address.trim_start_matches("0x"), 16).ok()?;
    Some((address, reads))
}

/// A part whose transfers go to the log, a line for each from its START to its STOP: the bytes
/// written, then `->` and the bytes read after a repeated START.
struct Logged {
    part: Box<dyn I2cDevice>,
    address: u8,
    /// Log the transfers that read too.
    reads: bool,
    lines: Arc<Mutex<Vec<String>>>,
    written: Vec<u8>,
    read: Vec<u8>,
    /// The part did not acknowledge its address or a byte.
    refused: bool,
}

impl Logged {
    fn end(&mut self) {
        let written = std::mem::take(&mut self.written);
        let read = std::mem::take(&mut self.read);
        let refused = std::mem::take(&mut self.refused);
        if (written.is_empty() && read.is_empty() && !refused) || !(read.is_empty() || self.reads) {
            return;
        }
        let mut line = format!("I2C 0x{:02x}:", self.address);
        for byte in &written {
            let _ = write!(line, " {byte:02x}");
        }
        if !read.is_empty() {
            line.push_str(" ->");
            for byte in &read {
                let _ = write!(line, " {byte:02x}");
            }
        }
        if refused {
            line.push_str(" (not acknowledged)");
        }
        self.lines.lock().unwrap().push(line);
    }
}

impl I2cDevice for Logged {
    fn start(&mut self, read: bool) -> bool {
        // A write after a repeated START is another transfer; a read answers the bytes before it.
        if !read || !self.read.is_empty() {
            self.end();
        }
        let acknowledged = self.part.start(read);
        self.refused |= !acknowledged;
        acknowledged
    }
    fn write(&mut self, byte: u8) -> bool {
        self.written.push(byte);
        let acknowledged = self.part.write(byte);
        self.refused |= !acknowledged;
        acknowledged
    }
    fn read(&mut self, ack: bool) -> u8 {
        let byte = self.part.read(ack);
        self.read.push(byte);
        byte
    }
    fn stop(&mut self) {
        self.part.stop();
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part that takes two bytes, and reads as 0x12.
    struct Part(u8);

    impl I2cDevice for Part {
        fn start(&mut self, _read: bool) -> bool {
            self.0 = 0;
            true
        }
        fn write(&mut self, _byte: u8) -> bool {
            self.0 += 1;
            self.0 <= 2
        }
        fn read(&mut self, _ack: bool) -> u8 {
            0x12
        }
        fn stop(&mut self) {}
    }

    fn transfers(setting: &str) -> Vec<String> {
        let log = I2cLog {
            part: parse(setting),
            ..I2cLog::default()
        };
        let mut part = log.on_bus(0x71, Box::new(Part(0)));
        part.start(false);
        part.write(0x21);
        part.write(0x97);
        part.stop();
        part.start(false);
        part.write(0x8b);
        part.start(true);
        part.read(false);
        part.stop();
        part.start(false);
        for byte in [1, 2, 3] {
            part.write(byte);
        }
        part.stop();
        log.take()
    }

    #[test]
    fn logs_the_transfers_of_the_named_part() {
        let writes = ["I2C 0x71: 21 97", "I2C 0x71: 01 02 03 (not acknowledged)"];
        assert_eq!(transfers("0x71"), writes);
        assert_eq!(
            transfers("71:all"),
            [writes[0], "I2C 0x71: 8b -> 12", writes[1]]
        );
        assert!(transfers("0x24").is_empty());
        assert!(transfers("").is_empty());
    }
}
