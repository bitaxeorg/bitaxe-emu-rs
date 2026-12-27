//! The boards of the Bitaxe family, and the NerdAxe and NerdQAxe boards: what each one carries, by
//! board number, or by name and revision for the NerdAxe and NerdQAxe boards, which have none.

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
    /// TPS53647 over PMBus, in NVM mode, its ENABLE pin on PWR_EN (GPIO10, active high, pulled
    /// down) and its VR_RDY on GPIO11, pulled up to 3.3 V; the board has [`Spec::phases`] of them.
    Tps53647,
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
    /// The GPIO that drives EN/UVLO, pulled down, instead of a divider of the input that holds it
    /// high.
    pub en_gpio: Option<usize>,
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
    /// EMC2302 at `address`, two fans, and two board sensors of the TMP1075 orderable `sensor`,
    /// each at its address by its [`Spot`] (their ALERT pins unconnected).
    Emc2302 {
        address: u8,
        sensor: Tmp1075Variant,
        spots: [(u8, Spot); 2],
    },
}

/// What a board temperature sensor sits by.
#[derive(Clone, Copy, Debug)]
pub enum Spot {
    /// The first or the second half of the chips (0 or 1), along the chain.
    HalfOfChips(usize),
    /// All the chips.
    Chips,
    /// The core regulator's power stages.
    Regulator,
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
    /// The board number printed on the board; none on a NerdAxe or a NerdQAxe.
    pub number: Option<u16>,
    /// `Bitaxe`, `NerdAxe` or `NerdQAxe`.
    pub brand: &'static str,
    /// The family within the brand, empty for the first NerdAxe, `+` or `++` for a NerdQAxe.
    pub family: &'static str,
    /// The revision printed on a board without a number (`rev5.1.2`), empty on the others.
    pub revision: &'static str,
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
    /// The GPIO that enables the LDOs of the chips' other supplies (active high, pulled down), on
    /// the boards with one: without them the chips are off.
    pub ldo_enable: Option<usize>,
    /// GPIO12 senses a plug in the DC jack (high with one), which the 204 powers its chip only
    /// with: the board keeps a plug in.
    pub jack_sense: bool,
    pub art: &'static Art,
}

impl Spec {
    pub fn name(&self) -> String {
        let model = match self.brand {
            "Bitaxe" => format!("Bitaxe {}", self.family),
            _ => self.model(),
        };
        format!("{model} {}", self.variant())
    }

    /// The board within its model: its number, or the revision of a board without one.
    pub fn variant(&self) -> String {
        self.number
            .map_or_else(|| self.revision.to_string(), |n| n.to_string())
    }

    /// The board's name in features, firmware files and on the command line: its number
    /// (`bitaxe-601`), or the model of a board without one (`nerdaxe-gamma`, `nerdqaxe-plus`).
    pub fn id(&self) -> String {
        let within = match self.number {
            Some(n) => n.to_string(),
            None => self.family.to_ascii_lowercase().replace('+', "-plus"),
        };
        let id = format!("{}-{}", self.prefix(), within.trim_start_matches('-'));
        id.trim_end_matches('-').to_string()
    }

    /// [`Spec::id`] with the revision of a board without a number (`nerdqaxe-plus-rev5.0`).
    pub fn full_id(&self) -> String {
        match self.number {
            Some(_) => self.id(),
            None => format!("{}-{}", self.id(), self.revision),
        }
    }

    /// The model as its maker names it, without the number: the Bitaxe's family (`Gamma`), or the
    /// whole name of a NerdAxe (`NerdAxe Gamma`) or a NerdQAxe (`NerdQAxe+`).
    pub fn model(&self) -> String {
        match (self.brand, self.family) {
            ("Bitaxe", family) => family.to_string(),
            (brand, "") => brand.to_string(),
            ("NerdQAxe", family) => format!("NerdQAxe{family}"),
            (brand, family) => format!("{brand} {family}"),
        }
    }

    /// The prefix of the board's feature and firmware files: `bitaxe`, `nerdaxe` or `nerdqaxe`.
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

/// The Hex boards' EMC2302-2, and their sensors, A0 on SDA (0x4A) or SCL (0x4B).
const fn hex_cooling(sensor: Tmp1075Variant) -> Cooling {
    Cooling::Emc2302 {
        address: 0x2f,
        sensor,
        spots: [(0x4a, Spot::HalfOfChips(0)), (0x4b, Spot::HalfOfChips(1))],
    }
}
/// The Hex's sensors: TMP1075 in VSSOP-8.
const HEX_COOLING: Cooling = hex_cooling(Tmp1075Variant::Tmp1075);
/// The SupraHex's sensors: TMP1075N in SOT563.
const SUPRA_HEX_COOLING: Cooling = hex_cooling(Tmp1075Variant::Tmp1075N);
/// The NerdQAxe boards' EMC2302-1, and their TMP1075N, one by the chips (A0 low), one under the
/// power stages (A0 high).
const NERDQAXE_COOLING: Cooling = Cooling::Emc2302 {
    address: 0x2e,
    sensor: Tmp1075Variant::Tmp1075N,
    spots: [(0x48, Spot::Chips), (0x49, Spot::Regulator)],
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

// The NerdQAxe boards: the same module, its USB-C port on the right; the first fan on the cooler
// over the chips, the second one behind the board, out of the picture.
static NERDQAXE_PLUS: Art = Art {
    png: include_bytes!("../../assets/nerdqaxe-plus-front.png"),
    display_center: (495.5, 123.0),
    display_size: (359.0, 192.0),
    display_rotation: 0,
    reset: None,
    boot: Some((755.0, 47.0)),
    fans: &[((395.0, 868.0), 670.0)],
};
static NERDQAXE_PLUS_PLUS: Art = Art {
    png: include_bytes!("../../assets/nerdqaxe-plus-plus-front.png"),
    display_center: (457.0, 115.0),
    display_size: (332.0, 176.0),
    display_rotation: 0,
    reset: None,
    boot: Some((696.0, 45.0)),
    fans: &[((364.0, 902.0), 620.0)],
};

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
    en_gpio: None,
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
    en_gpio: None,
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
    en_gpio: None,
});
/// The NajaDuo's and GammaHex's first TPS546: VSEL open (1.0 V), MSEL2 open (two phases,
/// 52 A / 40 A), EN/UVLO on the chips' power enable (GPIO10).
const TPS546_PWR_EN: Vcore = Vcore::Tps546(Tps546Pins {
    vout: 1.0,
    scale_loop: 0.5,
    vout_min: 0.5,
    vout_max: 1.5,
    slaves: 1,
    oc_fault: 52.0,
    oc_warn: 40.0,
    en_gpio: Some(10),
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

/// A board without a number.
const fn unnumbered(
    family: &'static str,
    asic: Asic,
    chips: usize,
    vcore: Vcore,
    cooling: Cooling,
    art: &'static Art,
) -> Spec {
    Spec {
        number: None,
        brand: "Bitaxe",
        family,
        revision: "",
        asic,
        chips,
        domains: 1,
        vcore,
        cooling,
        display: Display::Oled,
        input_v: 5.0,
        phases: 1,
        ldo_enable: None,
        jack_sense: false,
        art,
    }
}

const fn board(
    number: u16,
    family: &'static str,
    asic: Asic,
    chips: usize,
    vcore: Vcore,
    cooling: Cooling,
    art: &'static Art,
) -> Spec {
    let mut spec = unnumbered(family, asic, chips, vcore, cooling, art);
    spec.number = Some(number);
    spec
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

/// A board whose `gpio` enables the LDOs of the chips' other supplies.
const fn ldo_enable(mut spec: Spec, gpio: usize) -> Spec {
    spec.ldo_enable = Some(gpio);
    spec
}

/// A NerdAxe: its brand, and the LilyGO T-Display-S3's colour LCD.
const fn nerdaxe(mut spec: Spec, revision: &'static str, upright: u8) -> Spec {
    spec.revision = revision;
    spec.brand = "NerdAxe";
    colour_lcd(spec, upright)
}

/// A NerdQAxe: four chips in parallel on `phases` phases of the 12 V regulator, their LDOs on
/// GPIO13, and the T-Display-S3 with its port on the right.
const fn nerdqaxe(
    family: &'static str,
    revision: &'static str,
    asic: Asic,
    vcore: Vcore,
    phases: u8,
    art: &'static Art,
) -> Spec {
    let mut spec = unnumbered(family, asic, 4, vcore, NERDQAXE_COOLING, art);
    spec.revision = revision;
    spec.brand = "NerdQAxe";
    ldo_enable(
        colour_lcd(twelve_volts(spec, 1, phases), MADCTL_MV | MADCTL_MX),
        13,
    )
}

use Asic::*;

/// Every board, in the order of the window's menu.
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
    // The NerdAxe boards.
    nerdaxe(
        unnumbered("", Bm1366, 1, DAC_80K, EMC2101_INTERNAL, &NERDAXE),
        "rev1.0.2",
        MADCTL_MV | MADCTL_MY,
    ),
    nerdaxe(
        unnumbered(
            "Gamma",
            Bm1370,
            1,
            TPS546_1V2,
            EMC2101_DIODE,
            &NERDAXE_GAMMA,
        ),
        "rev2.3",
        MADCTL_MV | MADCTL_MY,
    ),
    ldo_enable(
        nerdaxe(
            twelve_volts(
                unnumbered("Gaia", Bm1373, 1, TPS546_1V2, EMC2101_DIODE, &NERDAXE_GAIA),
                1,
                1,
            ),
            "rev1.2",
            MADCTL_MV | MADCTL_MX,
        ),
        12,
    ),
    // The NerdQAxe boards.
    nerdqaxe("+", "rev5.0", Bm1368, Vcore::Tps53647, 2, &NERDQAXE_PLUS),
    nerdqaxe(
        "++",
        "rev5.1.2",
        Bm1370,
        Vcore::Tps53647,
        3,
        &NERDQAXE_PLUS_PLUS,
    ),
];

/// The NerdQAxe++ of revision 7, a TPS546 in place of the TPS53647, which answers no more; what its
/// VSEL and MSEL2 pins carry is not known, taken as open.
const NERDQAXE_PLUS_PLUS_REV7: Spec =
    nerdqaxe("++", "rev7", Bm1370, TPS546_PWR_EN, 2, &NERDQAXE_PLUS_PLUS);

/// Revisions of the boards of [`BOARDS`] with other parts, out of the window's menu.
static REVISIONS: &[Spec] = &[NERDQAXE_PLUS_PLUS_REV7];

/// Family names for the latest board of each Bitaxe family.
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
];

/// The brands' prefixes in the names of features and firmware files.
const PREFIXES: [&str; 3] = ["bitaxe", "nerdaxe", "nerdqaxe"];

/// The board of [`BOARDS`] or [`REVISIONS`] with this [`Spec::id`] or [`Spec::full_id`].
fn by_id(id: &str) -> Option<&'static Spec> {
    let mut boards = BOARDS.iter().chain(REVISIONS);
    boards.find(|b| b.id() == id || b.full_id() == id)
}

/// `name` in lower case, a NerdQAxe's `+` as in [`Spec::id`].
fn normalized(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('+', "-plus")
}

/// A board by number (`601`), Bitaxe family (`gamma`, `bitaxe-gamma`), [`Spec::id`] (`bitaxe-601`,
/// `nerdaxe-gamma`, `nerdqaxe-plus` or `nerdqaxe+`) or [`Spec::full_id`] (`nerdqaxe-plus-rev5.0`).
pub fn find(name: &str) -> Option<&'static Spec> {
    let name = normalized(name);
    let alias = |name: &str| {
        ALIASES
            .iter()
            .find(|(alias, _)| *alias == name)
            .map(|a| a.1)
    };
    let family = name.strip_prefix("bitaxe-").and_then(alias);
    match alias(&name).or(family).or_else(|| name.parse().ok()) {
        Some(number) => BOARDS.iter().find(|b| b.number == Some(number)),
        None => by_id(&name),
    }
}

/// The board a firmware file is named after (`esp-miner-rs-bitaxe-601.bin`,
/// `esp-miner-rs-nerdaxe-gamma.bin`, `esp-miner-rs-nerdqaxe-plus.bin`).
pub fn from_file_name(path: &std::path::Path) -> Option<&'static Spec> {
    let name = normalized(path.file_name()?.to_str()?);
    PREFIXES.iter().find_map(|prefix| {
        let id = &name[name.find(prefix)?..];
        let id = id
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .next()?;
        // The longest run of leading words that names a board.
        let ends = id.match_indices('-').map(|(at, _)| at).chain([id.len()]);
        ends.collect::<Vec<_>>().into_iter().rev().find_map(|end| {
            // A name followed by a board number is not that of a board without one.
            let next = id[end..].split('-').nth(1).unwrap_or_default();
            let numbered = next.parse::<u32>().is_ok_and(|n| n >= 100);
            by_id(&id[..end]).filter(|b| b.number.is_some() || !numbered)
        })
    })
}

/// The board numbers, or names of the boards without one, and the family names, for messages.
pub fn list() -> String {
    let boards: Vec<String> = BOARDS
        .iter()
        .map(|b| b.number.map_or_else(|| b.id(), |n| n.to_string()))
        .chain(REVISIONS.iter().map(Spec::full_id))
        .collect();
    let names: Vec<String> = ALIASES
        .iter()
        .map(|(alias, n)| format!("{alias} ({n})"))
        .collect();
    format!("{}; or {}", boards.join(", "), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_boards_by_number_name_and_file() {
        assert_eq!(find("601").unwrap().number, Some(601));
        assert_eq!(find("bitaxe-gamma-hex").unwrap().number, Some(1300));
        assert_eq!(find("Ultra").unwrap().number, Some(207));
        assert!(find("999").is_none());
        let path = std::path::Path::new("/tmp/esp-miner-rs-bitaxe-1201.bin");
        assert_eq!(from_file_name(path).unwrap().number, Some(1201));
        assert_eq!(find("601").unwrap().name(), "Bitaxe Gamma 601");
        assert_eq!(find("601").unwrap().model(), "Gamma");
        assert_eq!(find("601").unwrap().full_id(), "bitaxe-601");
        let path = std::path::Path::new("/tmp/esp-miner-rs-bitaxe-601-debug.elf");
        assert_eq!(from_file_name(path).unwrap().number, Some(601));
        assert!(find("bitaxe-nerdaxe-gamma").is_none());
        let wrong = std::path::Path::new("/tmp/esp-miner-rs-bitaxe-gamma.bin");
        assert!(from_file_name(wrong).is_none());
        for b in BOARDS {
            assert_eq!(b.chips % b.domains, 0, "{}", b.id());
        }
    }

    #[test]
    fn nerd_boards_go_by_name_and_revision() {
        for (id, name, revision) in [
            ("nerdaxe", "NerdAxe", "rev1.0.2"),
            ("nerdaxe-gamma", "NerdAxe Gamma", "rev2.3"),
            ("nerdaxe-gaia", "NerdAxe Gaia", "rev1.2"),
            ("nerdqaxe-plus", "NerdQAxe+", "rev5.0"),
            ("nerdqaxe-plus-plus", "NerdQAxe++", "rev5.1.2"),
        ] {
            let board = find(id).unwrap();
            assert_eq!(board.number, None);
            assert_eq!(board.id(), id);
            assert_eq!(
                (board.model(), board.variant()),
                (name.into(), revision.into())
            );
            assert_eq!(board.name(), format!("{name} {revision}"));
            assert!(std::ptr::eq(find(&board.full_id()).unwrap(), board));
            for file in [format!("esp-miner-rs-{id}.bin"), format!("{id}-debug.elf")] {
                let found = from_file_name(std::path::Path::new(&file)).unwrap();
                assert!(std::ptr::eq(found, board), "{file}");
            }
        }
        let plus_plus = find("NerdQAxe++").unwrap();
        assert_eq!(plus_plus.id(), "nerdqaxe-plus-plus");
        let file = std::path::Path::new("esp-miner-factory-NerdQAxe++-v1.1.3.bin");
        assert!(std::ptr::eq(from_file_name(file).unwrap(), plus_plus));
        let numbered = std::path::Path::new("esp-miner-rs-nerdaxe-5601.bin");
        assert!(from_file_name(numbered).is_none());
        let rev7 = find("nerdqaxe-plus-plus-rev7").unwrap();
        assert_eq!(rev7.name(), "NerdQAxe++ rev7");
        assert!(matches!(rev7.vcore, Vcore::Tps546(_)));
        assert!(matches!(plus_plus.vcore, Vcore::Tps53647));
        for name in [
            "5204",
            "5601",
            "nerdaxe-6201",
            "bitaxe-nerdaxe",
            "nerdqaxe",
            "plus",
        ] {
            assert!(find(name).is_none(), "{name}");
        }
    }
}
