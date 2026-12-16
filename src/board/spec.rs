//! The boards of the Bitaxe family, and the NerdAxe boards: what each one carries, by board
//! number (for a NerdAxe, 5000 plus the number of the Bitaxe it is closest to).

use emc2101::model::AlertPullUp;
use emc2103::model::ShdnSel;
use tmp1075::model::Variant as Tmp1075Variant;

use super::bm13xx::Asic;
use super::st7789::{MADCTL_MV, MADCTL_MX, MADCTL_MY};

/// The core regulator.
#[derive(Clone, Copy, Debug)]
pub enum Vcore {
    /// TPS40305 buck whose feedback node a DS4432 current DAC moves (output 0,
    /// full-scale resistor `rfs_ohm`), enabled by PWR_EN (GPIO10, active low),
    /// an INA260 on the input and the output on ADC1 (GPIO2).
    Dac { rfs_ohm: f32 },
    /// TPS546D24A over PMBus, and what its pins give it.
    Tps546(Tps546Pins),
}

/// What a board's TPS546D24A reads on its strap pins at power-up, and its EN/UVLO pin.
#[derive(Clone, Copy, Debug)]
pub struct Tps546Pins {
    /// VSEL: VOUT_COMMAND, V.
    pub vout: f32,
    /// VSEL: VOUT_SCALE_LOOP.
    pub scale_loop: f32,
    /// VSEL: VOUT_MIN and VOUT_MAX, V.
    pub vout_min: f32,
    pub vout_max: f32,
    /// MSEL2: STACK_CONFIG, the devices of the stack after this one.
    pub slaves: u8,
    /// MSEL2: IOUT_OC_FAULT_LIMIT and IOUT_OC_WARN_LIMIT, A.
    pub oc_fault: f32,
    pub oc_warn: f32,
    /// EN/UVLO is driven by the chips' power enable GPIO, pulled down, instead of a divider of
    /// the input that holds it high.
    pub en_gpio: bool,
}

/// The fan controller and the temperature sensors.
#[derive(Clone, Copy, Debug)]
pub enum Cooling {
    /// EMC2101-R, one fan, and the pull-up on its ALERT/TACH pin, which the fan's tachometer drives.
    /// `internal_sensor`: the chip temperature is read from its internal sensor, next to the chip,
    /// its DP and DN pins left open; otherwise they carry the chip's diode, or a transistor by it.
    Emc2101 {
        internal_sensor: bool,
        pull_up: AlertPullUp,
    },
    /// EMC2103-2, one fan, the diodes of two chips (indexes) on External Diodes 1 and 2, and the
    /// decode of the pull-up on its SHDN_SEL pin. The TRIP_SET pin is left open (65 °C).
    Emc2103 {
        diodes: [usize; 2],
        shdn_sel: ShdnSel,
    },
    /// EMC2302, two fans, and two board sensors of the TMP1075 orderable `sensors` (0x4A and
    /// 0x4B, their ALERT pins unconnected).
    Emc2302 { sensors: Tmp1075Variant },
}

#[derive(Clone, Copy, Debug)]
pub enum Display {
    /// SSD1306 128 × 32 OLED on I2C.
    Oled,
    /// ST7789 320 × 170 LCD on the 8-bit parallel bus; `upright` is the MADCTL
    /// access order in which its image reads upright.
    St7789 { upright: u8 },
}

/// Where things are on a board's picture (its pixels).
#[derive(Clone, Copy, Debug)]
pub struct Art {
    pub png: &'static [u8],
    /// Center and size of the display's active area.
    pub display_center: (f32, f32),
    pub display_size: (f32, f32),
    /// Clockwise turn of the display image on the picture, degrees (0, 90, 180, 270).
    pub display_rotation: u16,
    /// The RESET and BOOT buttons, when the board has them.
    pub reset: Option<(f32, f32)>,
    pub boot: Option<(f32, f32)>,
    /// Fans drawn on the picture: center and size.
    pub fans: &'static [((f32, f32), f32)],
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// The board number printed on the board, or for a NerdAxe 5000 plus that of the Bitaxe it is
    /// closest to.
    pub number: u16,
    /// `Bitaxe` or `NerdAxe`.
    pub brand: &'static str,
    /// The family within the brand, empty for the first NerdAxe.
    pub family: &'static str,
    pub asic: Asic,
    pub chips: usize,
    /// Voltage domains in series, the chips split evenly among them.
    pub domains: usize,
    pub vcore: Vcore,
    pub cooling: Cooling,
    pub display: Display,
    /// Nominal input voltage, V.
    pub input_v: f32,
    /// Regulator phases.
    pub phases: u8,
    /// The GPIO that enables the chips' power (active high), on the boards with one: GPIO10, or
    /// GPIO12 on the NerdAxe Gaia (its chip's LDOs).
    pub asic_enable: Option<usize>,
    /// GPIO12 senses a plug in the DC jack (high with one), which the 204 powers its chip only
    /// with: the board keeps a plug in.
    pub jack_sense: bool,
    pub art: &'static Art,
}

impl Spec {
    pub fn name(&self) -> String {
        if self.family.is_empty() {
            format!("{} {}", self.brand, self.number)
        } else {
            format!("{} {} {}", self.brand, self.family, self.number)
        }
    }

    /// The model as its maker names it, without the number: the Bitaxe's family (`Gamma`), or the
    /// NerdAxe's whole name (`NerdAxe Gamma`).
    pub fn model(&self) -> String {
        match (self.brand, self.family) {
            ("Bitaxe", family) => family.to_string(),
            (brand, "") => brand.to_string(),
            (brand, family) => format!("{brand} {family}"),
        }
    }

    /// The prefix of the board's feature and firmware files: `bitaxe` or `nerdaxe`.
    pub fn prefix(&self) -> String {
        self.brand.to_ascii_lowercase()
    }

    pub fn fans(&self) -> usize {
        match self.cooling {
            Cooling::Emc2302 { .. } => 2,
            _ => 1,
        }
    }
}

/// The Hex's sensors: TMP1075 in VSSOP-8.
const HEX_COOLING: Cooling = Cooling::Emc2302 {
    sensors: Tmp1075Variant::Tmp1075,
};
/// The SupraHex's sensors: TMP1075N in SOT563, A0 on SDA (0x4A) or SCL (0x4B).
const SUPRA_HEX_COOLING: Cooling = Cooling::Emc2302 {
    sensors: Tmp1075Variant::Tmp1075N,
};

/// OLED active area on the pictures rendered at the Gamma's scale.
const OLED: (f32, f32) = (256.0, 64.0);
/// The fan over the fan outline of the Gamma-sized boards.
const GAMMA_FAN: &[((f32, f32), f32)] = &[((344.0, 740.0), 400.0)];

const fn oled_art(
    png: &'static [u8],
    display_center: (f32, f32),
    reset: Option<(f32, f32)>,
    boot: Option<(f32, f32)>,
    fans: &'static [((f32, f32), f32)],
) -> Art {
    Art {
        png,
        display_center,
        display_size: OLED,
        display_rotation: 0,
        reset,
        boot,
        fans,
    }
}

static GAMMA: Art = oled_art(
    include_bytes!("../../assets/gamma-front.png"),
    (365.0, 87.0),
    Some((81.0, 621.0)),
    Some((82.0, 714.0)),
    GAMMA_FAN,
);
// The Max has no buttons (EN and IO0 only reach test pads); its OLED header is
// not populated in the picture.
static MAX: Art = oled_art(
    include_bytes!("../../assets/max-front.png"),
    (390.0, 84.0),
    None,
    None,
    GAMMA_FAN,
);
static ULTRA_205: Art = oled_art(
    include_bytes!("../../assets/ultra-205-front.png"),
    (365.0, 86.0),
    Some((82.0, 621.0)),
    Some((83.0, 713.0)),
    GAMMA_FAN,
);
static ULTRA_204: Art = oled_art(
    include_bytes!("../../assets/ultra-204-front.png"),
    (365.0, 84.0),
    Some((81.0, 622.0)),
    Some((81.0, 714.0)),
    GAMMA_FAN,
);
static ULTRA_207: Art = oled_art(
    include_bytes!("../../assets/ultra-207-front.png"),
    (365.0, 86.0),
    Some((82.0, 621.0)),
    Some((83.0, 713.0)),
    GAMMA_FAN,
);
static SUPRA_401: Art = oled_art(
    include_bytes!("../../assets/supra-401-front.png"),
    (364.0, 86.0),
    Some((81.0, 621.0)),
    Some((82.0, 713.0)),
    &[((343.0, 740.0), 400.0)],
);
static SUPRA_403: Art = oled_art(
    include_bytes!("../../assets/supra-403-front.png"),
    (365.0, 86.0),
    Some((82.0, 621.0)),
    Some((83.0, 713.0)),
    GAMMA_FAN,
);
// The Hex boards' fans are in the enclosure, not on the board.
static HEX: Art = oled_art(
    include_bytes!("../../assets/hex-front.png"),
    (681.0, 159.0),
    Some((446.0, 40.0)),
    Some((366.0, 40.0)),
    &[],
);
static SUPRA_HEX: Art = oled_art(
    include_bytes!("../../assets/suprahex-front.png"),
    (681.0, 159.0),
    Some((446.0, 40.0)),
    Some((366.0, 40.0)),
    &[],
);
static GAMMA_TURBO: Art = oled_art(
    include_bytes!("../../assets/gammaturbo-front.png"),
    (399.0, 85.0),
    Some((198.0, 1158.0)),
    Some((327.0, 1157.0)),
    &[((392.0, 801.0), 597.0)],
);
static NAJA_DUO: Art = Art {
    png: include_bytes!("../../assets/najaduo-front.png"),
    display_center: (300.0, 233.0),
    display_size: (374.0, 198.0),
    display_rotation: 0,
    reset: Some((354.0, 87.0)),
    boot: Some((253.0, 87.0)),
    fans: &[((911.0, 452.0), 620.0)],
};
// The buttons are on the back, under their labels at the top edge.
static GAMMA_HEX: Art = Art {
    png: include_bytes!("../../assets/gammahex-front.png"),
    display_center: (498.0, 184.0),
    display_size: (424.0, 225.0),
    display_rotation: 0,
    reset: Some((298.0, 41.0)),
    boot: Some((397.0, 41.0)),
    fans: &[((517.0, 832.0), 890.0)],
};

// The NerdAxe boards: the screen of the LilyGO T-Display-S3, landscape at the top (turned half a
// turn on the Gaia); BOOT (GPIO0), the module's key above its USB-C port when the port is on the
// right (the key below it is GPIO14, not modelled; its reset button is on its side, out of the
// picture); the fan over the chip's heatsink outline.
const fn nerdaxe_art(
    png: &'static [u8],
    display_center: (f32, f32),
    boot: (f32, f32),
    fans: &'static [((f32, f32), f32)],
) -> Art {
    Art {
        png,
        display_center,
        display_size: (453.0, 240.0),
        display_rotation: 0,
        reset: None,
        boot: Some(boot),
        fans,
    }
}

static NERDAXE: Art = nerdaxe_art(
    include_bytes!("../../assets/nerdaxe-front.png"),
    (371.0, 156.0),
    (40.0, 255.0),
    &[((347.0, 740.0), 400.0)],
);
static NERDAXE_GAMMA: Art = nerdaxe_art(
    include_bytes!("../../assets/nerdaxe-gamma-front.png"),
    (371.0, 156.0),
    (40.0, 255.0),
    &[((344.0, 751.0), 420.0)],
);
static NERDAXE_GAIA: Art = nerdaxe_art(
    include_bytes!("../../assets/nerdaxe-gaia-front.png"),
    (316.0, 151.0),
    (645.0, 55.0),
    &[((344.0, 751.0), 420.0)],
);

const DAC_80K: Vcore = Vcore::Dac { rfs_ohm: 80_000.0 };
const DAC_80K6: Vcore = Vcore::Dac { rfs_ohm: 80_600.0 };
/// VSEL: 68.1 kΩ to AGND alone (1.2 V); MSEL2 shorted to AGND (stand-alone, 52 A / 40 A).
const TPS546_1V2: Vcore = Vcore::Tps546(Tps546Pins {
    vout: 1.2,
    scale_loop: 0.5,
    vout_min: 0.5,
    vout_max: 1.5,
    slaves: 0,
    oc_fault: 52.0,
    oc_warn: 40.0,
    en_gpio: false,
});
/// The Hex boards' TPS546, VSEL: 17.8 kΩ to BP1V5 and 31.6 kΩ to AGND (3.4 V); MSEL2: 10 kΩ to
/// AGND (stand-alone, 39 A / 30 A).
const TPS546_HEX: Vcore = Vcore::Tps546(Tps546Pins {
    vout: 3.4,
    scale_loop: 0.125,
    vout_min: 2.0,
    vout_max: 6.0,
    slaves: 0,
    oc_fault: 39.0,
    oc_warn: 30.0,
    en_gpio: false,
});
/// The GammaTurbo's first TPS546, VSEL: 56.2 kΩ to AGND alone (1.15 V); MSEL2 open (two phases,
/// 52 A / 40 A).
const TPS546_GT: Vcore = Vcore::Tps546(Tps546Pins {
    vout: 1.15,
    scale_loop: 0.5,
    vout_min: 0.5,
    vout_max: 1.5,
    slaves: 1,
    oc_fault: 52.0,
    oc_warn: 40.0,
    en_gpio: false,
});
/// The NajaDuo's and GammaHex's first TPS546: VSEL open (1.0 V), MSEL2 open (two phases,
/// 52 A / 40 A), EN/UVLO on the chips' power enable.
const TPS546_PWR_EN: Vcore = Vcore::Tps546(Tps546Pins {
    vout: 1.0,
    scale_loop: 0.5,
    vout_min: 0.5,
    vout_max: 1.5,
    slaves: 1,
    oc_fault: 52.0,
    oc_warn: 40.0,
    en_gpio: true,
});
/// The EMC2103's SHDN_SEL pin without its pull-up resistor, which the board does not fit: the
/// decode of the largest pull-up, an Intel CPU diode on External Diode 1.
const SHDN_SEL_OPEN: ShdnSel = ShdnSel::IntelExternal1Eeprom;

/// 5.6 kΩ on ALERT/TACH: the EMC2101-R is configured by the host, its fan at full drive until it is.
const EMC2101_INTERNAL: Cooling = Cooling::Emc2101 {
    internal_sensor: true,
    pull_up: AlertPullUp::R5k6,
};
const EMC2101_DIODE: Cooling = Cooling::Emc2101 {
    internal_sensor: false,
    pull_up: AlertPullUp::R5k6,
};
/// The Max's 10 kΩ on ALERT/TACH: the fan stopped until the host drives it.
const EMC2101_MAX: Cooling = Cooling::Emc2101 {
    internal_sensor: false,
    pull_up: AlertPullUp::R10k,
};

const fn board(
    number: u16,
    family: &'static str,
    asic: Asic,
    chips: usize,
    vcore: Vcore,
    cooling: Cooling,
    art: &'static Art,
) -> Spec {
    Spec {
        number,
        brand: "Bitaxe",
        family,
        asic,
        chips,
        domains: 1,
        vcore,
        cooling,
        display: Display::Oled,
        input_v: 5.0,
        phases: 1,
        asic_enable: None,
        jack_sense: false,
        art,
    }
}

const fn twelve_volts(mut spec: Spec, domains: usize, phases: u8) -> Spec {
    spec.input_v = 12.0;
    spec.domains = domains;
    spec.phases = phases;
    spec
}

const fn colour_lcd(mut spec: Spec, upright: u8) -> Spec {
    spec.display = Display::St7789 { upright };
    spec
}

/// A board with a plug in its DC jack's sense (GPIO12).
const fn jack_sense(mut spec: Spec) -> Spec {
    spec.jack_sense = true;
    spec
}

/// A board whose `gpio` enables the chips' power.
const fn asic_enable(mut spec: Spec, gpio: usize) -> Spec {
    spec.asic_enable = Some(gpio);
    spec
}

/// A NerdAxe: its brand, and the LilyGO T-Display-S3's colour LCD.
const fn nerdaxe(mut spec: Spec, upright: u8) -> Spec {
    spec.brand = "NerdAxe";
    colour_lcd(spec, upright)
}

use Asic::*;

/// Every board, by number.
pub static BOARDS: &[Spec] = &[
    board(102, "Max", Bm1397, 1, DAC_80K, EMC2101_MAX, &MAX),
    board(
        201,
        "Ultra",
        Bm1366,
        1,
        DAC_80K,
        EMC2101_INTERNAL,
        &ULTRA_205,
    ),
    board(
        202,
        "Ultra",
        Bm1366,
        1,
        DAC_80K6,
        EMC2101_INTERNAL,
        &ULTRA_205,
    ),
    jack_sense(board(
        204,
        "Ultra",
        Bm1366,
        1,
        DAC_80K6,
        EMC2101_INTERNAL,
        &ULTRA_204,
    )),
    board(
        205,
        "Ultra",
        Bm1366,
        1,
        DAC_80K6,
        EMC2101_INTERNAL,
        &ULTRA_205,
    ),
    board(
        207,
        "Ultra",
        Bm1366,
        1,
        TPS546_1V2,
        EMC2101_DIODE,
        &ULTRA_207,
    ),
    twelve_volts(
        board(302, "Hex", Bm1366, 6, TPS546_HEX, HEX_COOLING, &HEX),
        3,
        1,
    ),
    twelve_volts(
        board(303, "Hex", Bm1366, 6, TPS546_HEX, HEX_COOLING, &HEX),
        3,
        1,
    ),
    board(
        400,
        "Supra",
        Bm1368,
        1,
        DAC_80K6,
        EMC2101_INTERNAL,
        &SUPRA_401,
    ),
    board(
        401,
        "Supra",
        Bm1368,
        1,
        DAC_80K6,
        EMC2101_INTERNAL,
        &SUPRA_401,
    ),
    board(
        402,
        "Supra",
        Bm1368,
        1,
        TPS546_1V2,
        EMC2101_DIODE,
        &SUPRA_403,
    ),
    board(
        403,
        "Supra",
        Bm1368,
        1,
        TPS546_1V2,
        EMC2101_DIODE,
        &SUPRA_403,
    ),
    board(600, "Gamma", Bm1370, 1, TPS546_1V2, EMC2101_DIODE, &GAMMA),
    board(601, "Gamma", Bm1370, 1, TPS546_1V2, EMC2101_DIODE, &GAMMA),
    board(602, "Gamma", Bm1370, 1, TPS546_1V2, EMC2101_DIODE, &GAMMA),
    board(603, "Gamma", Bm1370, 1, TPS546_1V2, EMC2101_DIODE, &GAMMA),
    // No published GammaDuo design: the Gamma picture and regulator pins stand in.
    board(
        650,
        "GammaDuo",
        Bm1370,
        2,
        TPS546_1V2,
        EMC2101_DIODE,
        &GAMMA,
    ),
    twelve_volts(
        board(
            701,
            "SupraHex",
            Bm1368,
            6,
            TPS546_HEX,
            SUPRA_HEX_COOLING,
            &SUPRA_HEX,
        ),
        3,
        1,
    ),
    twelve_volts(
        board(
            702,
            "SupraHex",
            Bm1368,
            6,
            TPS546_HEX,
            SUPRA_HEX_COOLING,
            &SUPRA_HEX,
        ),
        3,
        1,
    ),
    twelve_volts(
        board(
            801,
            "GammaTurbo",
            Bm1370,
            2,
            TPS546_GT,
            Cooling::Emc2103 {
                diodes: [0, 1],
                shdn_sel: SHDN_SEL_OPEN,
            },
            &GAMMA_TURBO,
        ),
        1,
        2,
    ),
    asic_enable(
        colour_lcd(
            twelve_volts(
                board(
                    1201,
                    "NajaDuo",
                    Bm1373,
                    2,
                    TPS546_PWR_EN,
                    Cooling::Emc2103 {
                        diodes: [0, 1],
                        shdn_sel: SHDN_SEL_OPEN,
                    },
                    &NAJA_DUO,
                ),
                2,
                2,
            ),
            MADCTL_MV | MADCTL_MY,
        ),
        10,
    ),
    asic_enable(
        colour_lcd(
            twelve_volts(
                board(
                    1300,
                    "GammaHex",
                    Bm1370,
                    6,
                    TPS546_PWR_EN,
                    Cooling::Emc2103 {
                        diodes: [0, 3],
                        shdn_sel: ShdnSel::IntelExternal1,
                    },
                    &GAMMA_HEX,
                ),
                2,
                4,
            ),
            MADCTL_MV | MADCTL_MX,
        ),
        10,
    ),
    // The NerdAxe boards.
    nerdaxe(
        board(5204, "", Bm1366, 1, DAC_80K, EMC2101_INTERNAL, &NERDAXE),
        MADCTL_MV | MADCTL_MY,
    ),
    nerdaxe(
        board(
            5601,
            "Gamma",
            Bm1370,
            1,
            TPS546_1V2,
            EMC2101_DIODE,
            &NERDAXE_GAMMA,
        ),
        MADCTL_MV | MADCTL_MY,
    ),
    asic_enable(
        nerdaxe(
            twelve_volts(
                board(
                    6201,
                    "Gaia",
                    Bm1373,
                    1,
                    TPS546_1V2,
                    EMC2101_DIODE,
                    &NERDAXE_GAIA,
                ),
                1,
                1,
            ),
            MADCTL_MV | MADCTL_MX,
        ),
        12,
    ),
];

/// Family names for the latest revision of each family, and the NerdAxe boards by name.
const ALIASES: &[(&str, u16)] = &[
    ("max", 102),
    ("ultra", 207),
    ("hex", 303),
    ("supra", 403),
    ("gamma", 603),
    ("gamma-duo", 650),
    ("supra-hex", 702),
    ("gamma-turbo", 801),
    ("naja-duo", 1201),
    ("gamma-hex", 1300),
    ("nerdaxe", 5204),
    ("nerdaxe-gamma", 5601),
    ("nerdaxe-gaia", 6201),
];

/// A board by number (`601`, `bitaxe-601`, `nerdaxe-5601`) or family name (`gamma`,
/// `nerdaxe-gamma`).
pub fn find(name: &str) -> Option<&'static Spec> {
    let name = name.trim().to_ascii_lowercase();
    let alias = |name: &str| {
        ALIASES
            .iter()
            .find(|(alias, _)| *alias == name)
            .map(|a| a.1)
    };
    if let Some(n) = alias(&name) {
        return BOARDS.iter().find(|b| b.number == n);
    }
    // a prefix names the brand the board must have
    let (brand, bare) = ["bitaxe", "nerdaxe"]
        .iter()
        .find_map(|p| Some((Some(*p), name.strip_prefix(p)?.strip_prefix('-')?)))
        .unwrap_or((None, &name));
    let number = match alias(bare) {
        Some(n) if brand != Some("nerdaxe") => n,
        _ => bare.parse().ok()?,
    };
    BOARDS
        .iter()
        .find(|b| b.number == number && brand.is_none_or(|p| b.prefix() == p))
}

/// The board a firmware file is named after (`esp-miner-rs-bitaxe-601.bin`,
/// `esp-miner-rs-nerdaxe-5601.bin`).
pub fn from_file_name(path: &std::path::Path) -> Option<&'static Spec> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    ["bitaxe-", "nerdaxe-"].iter().find_map(|prefix| {
        let at = name.find(prefix)? + prefix.len();
        let digits: String = name[at..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        find(&digits).filter(|b| b.prefix() == prefix.trim_end_matches('-'))
    })
}

/// The board numbers and family names, for messages.
pub fn list() -> String {
    let numbers: Vec<String> = BOARDS.iter().map(|b| b.number.to_string()).collect();
    let names: Vec<String> = ALIASES
        .iter()
        .map(|(alias, n)| format!("{alias} ({n})"))
        .collect();
    format!("{}; or {}", numbers.join(", "), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_boards_by_number_name_and_file() {
        assert_eq!(find("601").unwrap().number, 601);
        assert_eq!(find("bitaxe-gamma-hex").unwrap().number, 1300);
        assert_eq!(find("Ultra").unwrap().number, 207);
        assert!(find("999").is_none());
        let path = std::path::Path::new("/tmp/esp-miner-rs-bitaxe-1201.bin");
        assert_eq!(from_file_name(path).unwrap().number, 1201);
        assert_eq!(find("nerdaxe-gamma").unwrap().number, 5601);
        assert_eq!(find("nerdaxe-5204").unwrap().number, 5204);
        assert_eq!(find("NerdAxe").unwrap().name(), "NerdAxe 5204");
        assert_eq!(find("6201").unwrap().name(), "NerdAxe Gaia 6201");
        assert!(find("nerdaxe-601").is_none());
        assert_eq!(find("5601").unwrap().model(), "NerdAxe Gamma");
        assert_eq!(find("601").unwrap().model(), "Gamma");
        let path = std::path::Path::new("/tmp/esp-miner-rs-nerdaxe-6201.bin");
        assert_eq!(from_file_name(path).unwrap().number, 6201);
        let wrong = std::path::Path::new("/tmp/esp-miner-rs-bitaxe-5601.bin");
        assert!(from_file_name(wrong).is_none());
        for b in BOARDS {
            assert_eq!(b.chips % b.domains, 0, "{}", b.number);
        }
    }
}
