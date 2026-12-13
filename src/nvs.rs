//! Changes to the settings ESP-IDF's NVS keeps in the flash image.
//!
//! The partition table at 0x8000 gives the `nvs` partition: pages of 4 KB, each
//! a 32-byte header, a 32-byte bitmap of the entry states (two bits each, 2 for
//! written) and 126 entries of 32 bytes. An entry holds its namespace index,
//! type, span, chunk index, CRC-32, a 16-byte key and 8 bytes of data; the CRC
//! covers the entry without the CRC field, computed like the ROM's
//! `crc32_le(0xffffffff, ...)`.

const TABLE: usize = 0x8000;
const TABLE_ENTRY: usize = 32;
const TABLE_MAGIC: [u8; 2] = [0xaa, 0x50];
const TYPE_DATA: u8 = 1;
const SUBTYPE_NVS: u8 = 2;
const PAGE: usize = 4096;
const ENTRIES: usize = 126;
const ENTRY: usize = 32;
const WRITTEN: u8 = 2;
/// Unsigned integer types: U8, U16, U32, U64.
const UNSIGNED: [u8; 4] = [0x01, 0x02, 0x04, 0x08];

/// Offset and size of the `nvs` data partition.
fn partition(flash: &[u8]) -> Option<(usize, usize)> {
    (0..95).find_map(|i| {
        let e = flash.get(TABLE + i * TABLE_ENTRY..TABLE + (i + 1) * TABLE_ENTRY)?;
        if e[..2] != TABLE_MAGIC || e[2] != TYPE_DATA || e[3] != SUBTYPE_NVS {
            return None;
        }
        let offset = u32::from_le_bytes(e[4..8].try_into().ok()?) as usize;
        let size = u32::from_le_bytes(e[8..12].try_into().ok()?) as usize;
        Some((offset, size))
    })
}

/// CRC-32 as the ROM's `crc32_le(0xffffffff, ...)`: the register starts at 0.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn entry_crc(entry: &[u8]) -> u32 {
    let mut covered = Vec::with_capacity(ENTRY - 4);
    covered.extend_from_slice(&entry[..4]);
    covered.extend_from_slice(&entry[8..ENTRY]);
    crc32(&covered)
}

/// Writes `image`, a whole NVS partition or its first pages, in place of the
/// `nvs` partition, the rest of the partition erased. Returns the partition's
/// size.
pub fn replace(flash: &mut [u8], image: &[u8]) -> Result<usize, String> {
    let (offset, size) = partition(flash).ok_or("the flash has no nvs partition")?;
    if image.len() > size {
        return Err(format!(
            "an nvs image of {} bytes does not fit the {size} bytes of the partition",
            image.len()
        ));
    }
    let part = flash
        .get_mut(offset..offset + size)
        .ok_or("the nvs partition lies beyond the flash")?;
    part[..image.len()].copy_from_slice(image);
    part[image.len()..].fill(0xff);
    Ok(size)
}

/// Sets every written unsigned integer entry named `key` to `value`. Returns how
/// many it changed.
pub fn set_unsigned(flash: &mut [u8], key: &str, value: u64) -> usize {
    let Some((offset, size)) = partition(flash) else {
        return 0;
    };
    let mut changed = 0;
    for page in (offset..offset + size).step_by(PAGE) {
        let Some(bitmap) = flash.get(page + 32..page + 64).map(|b| b.to_vec()) else {
            break;
        };
        let mut i = 0;
        while i < ENTRIES {
            let state = (bitmap[i / 4] >> ((i % 4) * 2)) & 3;
            let at = page + 64 + i * ENTRY;
            let Some(entry) = flash.get_mut(at..at + ENTRY) else {
                break;
            };
            let span = usize::from(entry[2]).max(1);
            let name = entry[8..24].split(|&b| b == 0).next().unwrap_or_default();
            if state == WRITTEN && name == key.as_bytes() && UNSIGNED.contains(&entry[1]) {
                let width = usize::from(entry[1]);
                entry[24..24 + width].copy_from_slice(&value.to_le_bytes()[..width]);
                let crc = entry_crc(entry);
                entry[4..8].copy_from_slice(&crc.to_le_bytes());
                changed += 1;
            }
            i += if state == WRITTEN { span } else { 1 };
        }
    }
    changed
}

/// A Stratum V1 pool, as written into the settings by [`set_pool`]: `host` is
/// the address the chip sees (the emulator host is 10.0.2.2 from inside).
#[derive(Clone, Debug)]
pub struct Pool {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
}

const TYPE_U8: u8 = 0x01;
const TYPE_U16: u8 = 0x02;
const TYPE_SZ: u8 = 0x21;
const STATE_EMPTY: u8 = 3;
const STATE_WRITTEN: u8 = 2;
const STATE_ERASED: u8 = 0;
const PAGE_UNINITIALIZED: u32 = u32::MAX;
const PAGE_ACTIVE: u32 = 0xffff_fffe;
const MAIN_NAMESPACE: &str = "main";

fn page_state(flash: &[u8], page: usize) -> u32 {
    flash
        .get(page..page + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .unwrap_or(0)
}

fn entry_state(flash: &[u8], page: usize, i: usize) -> u8 {
    (flash[page + 32 + i / 4] >> ((i % 4) * 2)) & 3
}

fn set_entry_state(flash: &mut [u8], page: usize, i: usize, state: u8) {
    let at = page + 32 + i / 4;
    let shift = (i % 4) * 2;
    flash[at] = (flash[at] & !(3 << shift)) | (state << shift);
}

fn entry_key(entry: &[u8]) -> &[u8] {
    entry[8..24].split(|&b| b == 0).next().unwrap_or_default()
}

/// Initializes the erased page at `page` with sequence `seq`: the header
/// ESP-IDF and esp-nvs write (active, version 0xfe, CRC over bytes 4..28).
fn init_page(flash: &mut [u8], page: usize, seq: u32) {
    let mut header = [0xffu8; 32];
    header[0..4].copy_from_slice(&PAGE_ACTIVE.to_le_bytes());
    header[4..8].copy_from_slice(&seq.to_le_bytes());
    header[8] = 0xfe;
    let crc = crc32(&header[4..28]);
    header[28..32].copy_from_slice(&crc.to_le_bytes());
    flash[page..page + 32].copy_from_slice(&header);
}

/// Appends items to the active NVS page, opening a new page when it fills.
/// Superseded items are marked erased, as ESP-IDF marks them, so readers
/// see only the appended copy.
struct Appender<'a> {
    flash: &'a mut [u8],
    offset: usize,
    size: usize,
    page: usize,
    next: usize,
    max_seq: Option<u32>,
    ns_main: Option<u8>,
    max_ns: u8,
    written: u64,
}

impl<'a> Appender<'a> {
    fn pages(&self) -> Vec<usize> {
        (self.offset..self.offset + self.size)
            .step_by(PAGE)
            .filter(|&p| p + PAGE <= self.flash.len())
            .collect()
    }

    fn new(flash: &'a mut [u8]) -> Result<Self, String> {
        let (offset, size) =
            partition(flash).ok_or_else(|| "the flash has no nvs partition".to_string())?;
        let pages: Vec<usize> = (offset..offset + size)
            .step_by(PAGE)
            .filter(|&p| p + PAGE <= flash.len())
            .collect();
        let mut max_seq: Option<u32> = None;
        let mut active: Option<(usize, u32)> = None;
        for &page in &pages {
            let state = page_state(flash, page);
            if state == PAGE_UNINITIALIZED || state == 0 {
                continue;
            }
            let seq = u32::from_le_bytes(flash[page + 4..page + 8].try_into().unwrap());
            max_seq = Some(max_seq.map_or(seq, |m| m.max(seq)));
            if state == PAGE_ACTIVE && active.is_none_or(|(_, s)| seq >= s) {
                active = Some((page, seq));
            }
        }
        // The namespace index of `main` and the largest taken, where written.
        let (mut ns_main, mut max_ns) = (None, 0u8);
        for &page in &pages {
            let mut i = 0;
            while i < ENTRIES {
                if entry_state(flash, page, i) != STATE_WRITTEN {
                    i += 1;
                    continue;
                }
                let e = &flash[page + 64 + i * ENTRY..page + 64 + (i + 1) * ENTRY];
                let span = usize::from(e[2]).max(1);
                // Namespace entries hold the index they give their name.
                if e[0] == 0 && e[1] == TYPE_U8 {
                    if entry_key(e) == MAIN_NAMESPACE.as_bytes() {
                        ns_main = Some(e[24]);
                    }
                    max_ns = max_ns.max(e[24]);
                } else {
                    max_ns = max_ns.max(e[0]);
                }
                i += span;
            }
        }
        let mut app = Appender {
            flash,
            offset,
            size,
            page: 0,
            next: 0,
            max_seq,
            ns_main,
            max_ns,
            written: 0,
        };
        if let Some((page, _)) = active {
            app.page = page;
            app.next = (0..ENTRIES)
                .rev()
                .find(|&i| entry_state(app.flash, page, i) != STATE_EMPTY)
                .map_or(0, |i| i + 1);
        } else {
            app.open_page()?;
        }
        Ok(app)
    }

    /// The erased pages not in use yet.
    fn free_pages(&self) -> Vec<usize> {
        self.pages()
            .into_iter()
            .filter(|&p| {
                page_state(self.flash, p) == PAGE_UNINITIALIZED
                    && self.flash[p + 32..p + PAGE].iter().all(|&b| b == 0xff)
            })
            .collect()
    }

    /// Makes a free page the active one. ESP-IDF refuses a partition without
    /// a free page (`ESP_ERR_NVS_NO_FREE_PAGES`), so the last one stays free.
    fn open_page(&mut self) -> Result<(), String> {
        let free = self.free_pages();
        if free.len() < 2 {
            return Err("the nvs partition is full".into());
        }
        let seq = self.next_seq()?;
        init_page(self.flash, free[0], seq);
        self.max_seq = Some(seq);
        self.page = free[0];
        self.next = 0;
        Ok(())
    }

    fn next_seq(&self) -> Result<u32, String> {
        match self.max_seq {
            Some(s) => s
                .checked_add(1)
                .ok_or_else(|| "nvs sequence overflow".to_string()),
            None => Ok(0),
        }
    }

    /// The index of namespace `main`, writing its namespace entry (index 1 on
    /// an empty partition) when it has none.
    fn namespace_main(&mut self) -> Result<u8, String> {
        if let Some(ns) = self.ns_main {
            return Ok(ns);
        }
        let ns = self
            .max_ns
            .checked_add(1)
            .ok_or("too many nvs namespaces")?;
        if ns >= 254 {
            return Err("too many nvs namespaces".into());
        }
        self.write_primitive(0, TYPE_U8, MAIN_NAMESPACE, &[ns])?;
        self.ns_main = Some(ns);
        Ok(ns)
    }

    fn ensure(&mut self, need: usize) -> Result<(), String> {
        if need > ENTRIES {
            return Err(format!("an nvs item of {need} entries does not fit a page"));
        }
        if self.next + need <= ENTRIES {
            return Ok(());
        }
        let left = self.page;
        self.open_page()?;
        // The page left is full from now on (state 0xffff_fffc).
        self.flash[left] &= !0x02;
        Ok(())
    }

    /// Marks every written item named `key` in namespace `ns` erased.
    fn erase(&mut self, ns: u8, key: &str) {
        let mut spans = Vec::new();
        for page in self.pages() {
            let mut i = 0;
            while i < ENTRIES {
                if entry_state(self.flash, page, i) != STATE_WRITTEN {
                    i += 1;
                    continue;
                }
                let e = &self.flash[page + 64 + i * ENTRY..page + 64 + (i + 1) * ENTRY];
                let span = usize::from(e[2]).max(1);
                if e[0] == ns && entry_key(e) == key.as_bytes() {
                    spans.push((page, i, span));
                }
                i += span;
            }
        }
        for (page, i, span) in spans {
            for k in 0..span {
                set_entry_state(self.flash, page, i + k, STATE_ERASED);
            }
        }
    }

    fn stamp(&mut self, at: usize) {
        let crc = entry_crc(&self.flash[at..at + ENTRY]);
        self.flash[at + 4..at + 8].copy_from_slice(&crc.to_le_bytes());
    }

    fn key_field(entry: &mut [u8], key: &str) {
        entry[8..24].fill(0);
        entry[8..8 + key.len()].copy_from_slice(key.as_bytes());
    }

    fn write_primitive(&mut self, ns: u8, ty: u8, key: &str, value: &[u8]) -> Result<(), String> {
        if key.len() > 15 {
            return Err(format!("nvs key {key:?} is longer than 15 characters"));
        }
        self.ensure(1)?;
        let at = self.page + 64 + self.next * ENTRY;
        let entry = &mut self.flash[at..at + ENTRY];
        entry.fill(0xff);
        entry[0] = ns;
        entry[1] = ty;
        entry[2] = 1;
        entry[3] = 0xff;
        Self::key_field(entry, key);
        entry[24..24 + value.len()].copy_from_slice(value);
        self.stamp(at);
        set_entry_state(self.flash, self.page, self.next, STATE_WRITTEN);
        self.next += 1;
        self.written += 1;
        Ok(())
    }

    fn write_string(&mut self, ns: u8, key: &str, value: &str) -> Result<(), String> {
        if key.len() > 15 {
            return Err(format!("nvs key {key:?} is longer than 15 characters"));
        }
        // Sized items hold the string with its trailing NUL; the data follows
        // in whole entries of raw bytes.
        let mut data = value.as_bytes().to_vec();
        data.push(0);
        let span = 1 + data.len().div_ceil(ENTRY);
        self.ensure(span)?;
        let first = self.next;
        let at = self.page + 64 + first * ENTRY;
        let crc = crc32(&data);
        {
            let entry = &mut self.flash[at..at + ENTRY];
            entry.fill(0xff);
            entry[0] = ns;
            entry[1] = TYPE_SZ;
            entry[2] = u8::try_from(span).map_err(|_| "nvs string too long".to_string())?;
            entry[3] = 0xff;
            Self::key_field(entry, key);
            entry[24..26].copy_from_slice(&(data.len() as u16).to_le_bytes());
            entry[26..28].copy_from_slice(&0xffffu16.to_le_bytes());
            entry[28..32].copy_from_slice(&crc.to_le_bytes());
        }
        self.stamp(at);
        for (j, chunk) in data.chunks(ENTRY).enumerate() {
            let at = self.page + 64 + (first + 1 + j) * ENTRY;
            let entry = &mut self.flash[at..at + ENTRY];
            entry.fill(0xff);
            entry[..chunk.len()].copy_from_slice(chunk);
        }
        for k in 0..span {
            set_entry_state(self.flash, self.page, first + k, STATE_WRITTEN);
        }
        self.next += span;
        self.written += 1;
        Ok(())
    }
}

/// The pool object of a `pool_N` setting, for a plain Stratum V1 pool, with
/// the other fields at their defaults.
fn pool_json(pool: &Pool) -> String {
    serde_json::json!({
        "stratumProtocol": "SV1",
        "stratumURL": pool.host,
        "stratumPort": pool.port,
        "stratumUser": pool.user,
        "stratumPassword": pool.pass,
        "stratumSuggestedDifficulty": 1000,
        "stratumExtranonceSubscribe": false,
        "stratumTLS": 0,
        "stratumCert": "x",
        "stratumDecodeCoinbase": true,
        "stratumShareWarning": true,
        "stratumV2ChannelType": "extended",
        "stratumV2AuthorityPubkey": "",
        "stratumV2RequireAuth": false,
    })
    .to_string()
}

/// Writes `pool`, and `wifi` (an SSID and its passphrase) when given, into the
/// `main` namespace in both pool formats: the `pool_1` and `pool_2` objects
/// with their indices, which ESP-Miner reads since v2.15.0 and esp-miner-rs
/// too, and the `stratum*` and `fbstratum*` keys of the earlier releases. The
/// items they replace are marked erased. Returns the items written; on an
/// error the flash is left as it was.
pub fn set_pool(flash: &mut [u8], pool: &Pool, wifi: Option<(&str, &str)>) -> Result<u64, String> {
    let mut copy = flash.to_vec();
    let written = write_pool(&mut copy, pool, wifi)?;
    flash.copy_from_slice(&copy);
    Ok(written)
}

fn write_pool(flash: &mut [u8], pool: &Pool, wifi: Option<(&str, &str)>) -> Result<u64, String> {
    let mut app = Appender::new(flash)?;
    let ns = app.namespace_main()?;
    let mut keys: Vec<&str> = Vec::new();
    if wifi.is_some() {
        keys.extend(["wifissid", "wifipass"]);
    }
    keys.extend([
        "stratumurl",
        "stratumport",
        "stratumtls",
        "stratumuser",
        "stratumpass",
        "fbstratumurl",
        "fbstratumport",
        "fbstratumtls",
        "fbstratumuser",
        "fbstratumpass",
        "pool_1",
        "pool_2",
        "prim_idx",
        "sec_idx",
        "usefbstartum",
    ]);
    for key in &keys {
        app.erase(ns, key);
    }
    if let Some((ssid, pass)) = wifi {
        app.write_string(ns, "wifissid", ssid)?;
        app.write_string(ns, "wifipass", pass)?;
    }
    let port = pool.port.to_le_bytes();
    for prefix in ["stratum", "fbstratum"] {
        app.write_string(ns, &format!("{prefix}url"), &pool.host)?;
        app.write_primitive(ns, TYPE_U16, &format!("{prefix}port"), &port)?;
        app.write_primitive(ns, TYPE_U16, &format!("{prefix}tls"), &0u16.to_le_bytes())?;
        app.write_string(ns, &format!("{prefix}user"), &pool.user)?;
        app.write_string(ns, &format!("{prefix}pass"), &pool.pass)?;
    }
    let json = pool_json(pool);
    app.write_string(ns, "pool_1", &json)?;
    app.write_string(ns, "pool_2", &json)?;
    app.write_primitive(ns, TYPE_U16, "prim_idx", &0u16.to_le_bytes())?;
    app.write_primitive(ns, TYPE_U16, "sec_idx", &1u16.to_le_bytes())?;
    app.write_primitive(ns, TYPE_U16, "usefbstartum", &0u16.to_le_bytes())?;
    Ok(app.written)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flash with a partition table and an `nvs` partition at 0x9000 whose
    /// first page holds the namespace `main` and `selftest` = 1 (U16), as the
    /// factory images of ESP-Miner.
    fn flash() -> Vec<u8> {
        flash_with(0x6000)
    }

    /// [`flash`] with an `nvs` partition of `size` bytes.
    fn flash_with(size: u32) -> Vec<u8> {
        let mut f = vec![0xff; 0x10000];
        let t = &mut f[TABLE..TABLE + TABLE_ENTRY];
        t[..4].copy_from_slice(&[0xaa, 0x50, TYPE_DATA, SUBTYPE_NVS]);
        t[4..8].copy_from_slice(&0x9000u32.to_le_bytes());
        t[8..12].copy_from_slice(&size.to_le_bytes());
        let page = 0x9000;
        // an active page, sequence 0
        init_page(&mut f, page, 0);
        // entries 0 and 1 written, the others empty
        f[page + 32] = 0b1111_1010;
        let mut write = |i: usize, ns: u8, ty: u8, key: &str, data: [u8; 8]| {
            let at = page + 64 + i * ENTRY;
            let e = &mut f[at..at + ENTRY];
            e[..4].copy_from_slice(&[ns, ty, 1, 0xff]);
            e[8..24].fill(0);
            e[8..8 + key.len()].copy_from_slice(key.as_bytes());
            e[24..32].copy_from_slice(&data);
            let crc = entry_crc(e);
            e[4..8].copy_from_slice(&crc.to_le_bytes());
        };
        write(
            0,
            0,
            0x01,
            "main",
            [1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        );
        write(
            1,
            1,
            0x02,
            "selftest",
            [1, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        );
        f
    }

    #[test]
    fn crc_matches_an_esp_idf_entry() {
        // `selftest` = 1 in the NVS of an ESP-Miner v2.15.4 factory image
        let e = [
            0x01, 0x02, 0x01, 0xff, 0x82, 0x90, 0xb8, 0x55, 0x73, 0x65, 0x6c, 0x66, 0x74, 0x65,
            0x73, 0x74, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff,
        ];
        assert_eq!(entry_crc(&e), 0x55b8_9082);
    }

    #[test]
    fn clears_the_self_test_flag() {
        let mut f = flash();
        assert_eq!(set_unsigned(&mut f, "selftest", 0), 1);
        let e = &f[0x9000 + 64 + ENTRY..0x9000 + 64 + 2 * ENTRY];
        assert_eq!(&e[24..26], &[0, 0]);
        assert_eq!(&e[26..32], &[0xff; 6], "the rest of the data is left");
        assert_eq!(
            u32::from_le_bytes(e[4..8].try_into().unwrap()),
            entry_crc(e)
        );
        assert_eq!(set_unsigned(&mut f, "nothere", 0), 0);
    }

    #[test]
    fn replaces_the_partition() {
        let mut f = flash();
        let image = vec![0x5a; 0x1000];
        assert_eq!(replace(&mut f, &image), Ok(0x6000));
        assert!(f[0x9000..0xa000].iter().all(|&b| b == 0x5a));
        assert!(
            f[0xa000..0xf000].iter().all(|&b| b == 0xff),
            "the rest erased"
        );
        assert!(f[TABLE..TABLE + 2] == TABLE_MAGIC, "the table left");
        assert!(replace(&mut f, &vec![0; 0x7000]).is_err());
        assert!(replace(&mut vec![0xff; 0x10000], &image).is_err());
    }

    /// The written string named `key` in namespace 1, if any.
    fn get_sz(flash: &[u8], key: &str) -> Option<String> {
        let (offset, size) = partition(flash)?;
        for page in (offset..offset + size).step_by(PAGE) {
            let mut i = 0;
            while i < ENTRIES {
                if entry_state(flash, page, i) != STATE_WRITTEN {
                    i += 1;
                    continue;
                }
                let at = page + 64 + i * ENTRY;
                let e = &flash[at..at + ENTRY];
                let span = usize::from(e[2]).max(1);
                if e[0] == 1 && e[1] == TYPE_SZ && entry_key(e) == key.as_bytes() {
                    let len = usize::from(u16::from_le_bytes(e[24..26].try_into().unwrap()));
                    let mut raw = Vec::new();
                    for j in 1..span {
                        raw.extend_from_slice(&flash[at + j * ENTRY..at + (j + 1) * ENTRY]);
                    }
                    raw.truncate(len);
                    assert_eq!(
                        crc32(&raw),
                        u32::from_le_bytes(e[28..32].try_into().unwrap())
                    );
                    return String::from_utf8(raw)
                        .ok()
                        .map(|s| s.trim_end_matches('\0').to_string());
                }
                i += span;
            }
        }
        None
    }

    /// The written U16 named `key` in namespace 1, if any.
    fn get_u16(flash: &[u8], key: &str) -> Option<u16> {
        let (offset, size) = partition(flash)?;
        for page in (offset..offset + size).step_by(PAGE) {
            let mut i = 0;
            while i < ENTRIES {
                if entry_state(flash, page, i) != STATE_WRITTEN {
                    i += 1;
                    continue;
                }
                let e = &flash[page + 64 + i * ENTRY..page + 64 + (i + 1) * ENTRY];
                let span = usize::from(e[2]).max(1);
                if e[0] == 1 && e[1] == TYPE_U16 && entry_key(e) == key.as_bytes() {
                    return Some(u16::from_le_bytes(e[24..26].try_into().unwrap()));
                }
                i += span;
            }
        }
        None
    }

    /// Every written leading entry's CRC verifies.
    fn assert_crcs(flash: &[u8]) {
        let (offset, size) = partition(flash).unwrap();
        for page in (offset..offset + size).step_by(PAGE) {
            let mut i = 0;
            while i < ENTRIES {
                if entry_state(flash, page, i) != STATE_WRITTEN {
                    i += 1;
                    continue;
                }
                let at = page + 64 + i * ENTRY;
                let e = &flash[at..at + ENTRY];
                assert_eq!(
                    u32::from_le_bytes(e[4..8].try_into().unwrap()),
                    entry_crc(e)
                );
                i += usize::from(e[2]).max(1);
            }
        }
    }

    fn pool(host: &str, port: u16) -> Pool {
        Pool {
            host: host.into(),
            port,
            user: "bitaxe-emu".into(),
            pass: "x".into(),
        }
    }

    #[test]
    fn pool_overrides_the_factory_settings() {
        let mut f = flash();
        // a first pool, as the factory image ships one
        set_pool(&mut f, &pool("public-pool.io", 21496), None).unwrap();
        assert_eq!(get_sz(&f, "stratumurl").as_deref(), Some("public-pool.io"));
        // then the chosen one: the old items are erased, the new read back
        set_pool(
            &mut f,
            &pool("10.0.2.2", 3333),
            Some(("bitaxe-emu", "bitaxe-emu")),
        )
        .unwrap();
        assert_eq!(get_sz(&f, "stratumurl").as_deref(), Some("10.0.2.2"));
        assert_eq!(get_sz(&f, "fbstratumurl").as_deref(), Some("10.0.2.2"));
        assert_eq!(get_u16(&f, "stratumport"), Some(3333));
        assert_eq!(get_u16(&f, "stratumtls"), Some(0));
        assert_eq!(get_sz(&f, "stratumuser").as_deref(), Some("bitaxe-emu"));
        assert_eq!(get_sz(&f, "stratumpass").as_deref(), Some("x"));
        assert_eq!(get_sz(&f, "wifissid").as_deref(), Some("bitaxe-emu"));
        let json = get_sz(&f, "pool_1").unwrap();
        assert!(json.contains("\"stratumURL\":\"10.0.2.2\""), "{json}");
        assert!(json.contains("\"stratumPort\":3333"), "{json}");
        assert!(json.contains("\"stratumProtocol\":\"SV1\""), "{json}");
        assert_eq!(get_u16(&f, "prim_idx"), Some(0));
        assert_eq!(get_u16(&f, "sec_idx"), Some(1));
        assert_crcs(&f);
        assert_eq!(
            set_unsigned(&mut f, "selftest", 0),
            1,
            "other settings kept"
        );
    }

    #[test]
    fn pool_on_an_empty_nvs() {
        // a partition table and an erased nvs partition, as the CI flash has
        let mut f = vec![0xff; 0x10000];
        let t = &mut f[TABLE..TABLE + TABLE_ENTRY];
        t[..4].copy_from_slice(&[0xaa, 0x50, TYPE_DATA, SUBTYPE_NVS]);
        t[4..8].copy_from_slice(&0x9000u32.to_le_bytes());
        t[8..12].copy_from_slice(&0x6000u32.to_le_bytes());
        set_pool(
            &mut f,
            &pool("10.0.2.2", 3333),
            Some(("bitaxe-emu", "bitaxe-emu")),
        )
        .unwrap();
        // the page header is written and its CRC verifies
        let page = 0x9000;
        assert_eq!(page_state(&f, page), PAGE_ACTIVE);
        assert_eq!(
            u32::from_le_bytes(f[page + 28..page + 32].try_into().unwrap()),
            crc32(&f[page + 4..page + 28])
        );
        assert_eq!(get_sz(&f, "stratumurl").as_deref(), Some("10.0.2.2"));
        assert_eq!(get_sz(&f, "wifipass").as_deref(), Some("bitaxe-emu"));
        assert!(get_sz(&f, "pool_1").unwrap().contains("10.0.2.2"));
        assert_crcs(&f);
        assert!(set_pool(&mut vec![0xff; 0x10000], &pool("10.0.2.2", 3333), None).is_err());
    }

    #[test]
    fn pool_leaves_a_free_page() {
        // Two pages: the first fills, the second must stay free.
        let mut f = flash_with(0x2000);
        let mut writes = 0;
        loop {
            let before = f.clone();
            match set_pool(&mut f, &pool("10.0.2.2", 3333), None) {
                Ok(_) => writes += 1,
                Err(_) => {
                    assert_eq!(f, before, "a refused write changes nothing");
                    break;
                }
            }
            assert!(writes < 10);
        }
        assert!(writes >= 1);
        assert_eq!(page_state(&f, 0xa000), PAGE_UNINITIALIZED);
        assert_eq!(get_sz(&f, "stratumurl").as_deref(), Some("10.0.2.2"));
        assert_crcs(&f);

        // With a third page, the write goes on in the second one and the
        // first is marked full.
        let mut f = flash_with(0x3000);
        for _ in 0..writes + 1 {
            set_pool(&mut f, &pool("10.0.2.2", 3333), None).unwrap();
        }
        assert_eq!(page_state(&f, 0x9000), 0xffff_fffc);
        assert_eq!(page_state(&f, 0xa000), PAGE_ACTIVE);
        assert_eq!(page_state(&f, 0xb000), PAGE_UNINITIALIZED);
        assert_eq!(get_u16(&f, "stratumport"), Some(3333));
        assert_crcs(&f);
    }

    #[test]
    fn main_takes_a_free_namespace_index() {
        // The namespace `other` holds index 1 and no item yet.
        let mut f = flash();
        let at = 0x9000 + 64;
        f[at + 8..at + 24].fill(0);
        f[at + 8..at + 13].copy_from_slice(b"other");
        let crc = entry_crc(&f[at..at + ENTRY]);
        f[at + 4..at + 8].copy_from_slice(&crc.to_le_bytes());
        set_entry_state(&mut f, 0x9000, 1, STATE_ERASED);
        set_pool(&mut f, &pool("10.0.2.2", 3333), None).unwrap();
        let main = (0..ENTRIES).find_map(|i| {
            let e = &f[at + i * ENTRY..at + (i + 1) * ENTRY];
            (entry_state(&f, 0x9000, i) == STATE_WRITTEN && e[0] == 0 && entry_key(e) == b"main")
                .then_some(e[24])
        });
        assert_eq!(main, Some(2));
        assert_crcs(&f);
    }
}
