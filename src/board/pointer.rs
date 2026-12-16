//! The register pointer of I2C devices: the first byte written after the
//! address selects a register, the following bytes of the transfer go to it.

#[derive(Default)]
pub struct Pointer {
    /// The selected register.
    pub reg: u8,
    /// The next written byte selects the register.
    expect_reg: bool,
}

impl Pointer {
    /// A transfer starts.
    pub fn start(&mut self, read: bool) {
        self.expect_reg = !read;
    }

    /// A written byte: None when it selected the register, else the register
    /// it is data for.
    pub fn write(&mut self, byte: u8) -> Option<u8> {
        if self.expect_reg {
            self.reg = byte;
            self.expect_reg = false;
            None
        } else {
            Some(self.reg)
        }
    }
}
