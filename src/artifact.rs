//! Solved mainnet blocks to mine again, as ArtifactPool keeps them: a JSON
//! document (`artifactpool.block-artifact`, version 1) holding a block's header
//! and what a Stratum V1 job needs to rebuild it.
//!
//! Of that document the emulator reads `block.height`, `block.hash`,
//! `block.header.raw_hex` (the 80 header bytes as they are hashed),
//! `coinbase_merkle_branch` (the hashes the coinbase's txid is paired with up
//! to the merkle root, as they are hashed) and `replay`: the coinbase without
//! its extranonces (`coinbase1` before them, `coinbase2` after),
//! `extranonce1`, `extranonce2_size` and `winning_extranonce2`. Reading one
//! checks that these rebuild its header, whose hash is the block's and meets
//! the header's own target.

use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The `schema` and `schema_version` read.
const FORMAT: (&str, u64) = ("artifactpool.block-artifact", 1);

/// Block 756951, the mainnet block with the lowest hash, built in.
const BLOCK_756951: &str = include_str!("../artifacts/block-756951.json");

/// A solved block and the pieces of its coinbase.
#[derive(Clone, Debug)]
pub struct Artifact {
    /// The block's height, when the document gives it.
    pub height: Option<u64>,
    /// The header, as hashed.
    pub header: [u8; 80],
    /// The coinbase before its extranonces and after them.
    pub coinbase: [Vec<u8>; 2],
    pub extranonce1: Vec<u8>,
    /// The block's extranonce2; its length is the jobs' extranonce2 size.
    pub extranonce2: Vec<u8>,
    /// The hashes the coinbase's txid is paired with, bottom up, as hashed.
    pub branch: Vec<[u8; 32]>,
}

impl Artifact {
    /// Block 756951.
    pub fn built_in() -> Self {
        Self::parse(BLOCK_756951).expect("the built-in block checks out")
    }

    /// Reads and checks the document at `path`.
    pub fn open(path: &Path) -> Result<Self, String> {
        std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| Self::parse(&text))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Reads and checks a document.
    pub fn parse(text: &str) -> Result<Self, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
        let format = (
            field(&doc, "schema")?.as_str(),
            field(&doc, "schema_version")?.as_u64(),
        );
        if format != (Some(FORMAT.0), Some(FORMAT.1)) {
            return Err(format!("not an {} version {} document", FORMAT.0, FORMAT.1));
        }
        let header = bytes(&doc, "block.header.raw_hex")?
            .try_into()
            .map_err(|_| "block.header.raw_hex is not 80 bytes")?;
        let hash = bytes(&doc, "block.hash")?;
        let branch = field(&doc, "coinbase_merkle_branch")?
            .as_array()
            .ok_or("coinbase_merkle_branch is not a list")?
            .iter()
            .map(|node| {
                node.as_str()
                    .and_then(from_hex)
                    .and_then(|node| node.try_into().ok())
                    .ok_or("coinbase_merkle_branch holds something else than 32-byte hashes")
            })
            .collect::<Result<_, _>>()?;
        let extranonce2 = bytes(&doc, "replay.winning_extranonce2")?;
        let size = field(&doc, "replay.extranonce2_size")?.as_u64();
        if extranonce2.is_empty() || size != Some(extranonce2.len() as u64) {
            return Err("replay.winning_extranonce2 is not replay.extranonce2_size bytes".into());
        }
        let artifact = Artifact {
            height: field(&doc, "block.height").ok().and_then(Value::as_u64),
            header,
            coinbase: [
                bytes(&doc, "replay.coinbase1")?,
                bytes(&doc, "replay.coinbase2")?,
            ],
            extranonce1: bytes(&doc, "replay.extranonce1")?,
            extranonce2,
            branch,
        };
        if artifact.merkle_root(&artifact.extranonce2) != artifact.header[36..68] {
            return Err("its coinbase and branch do not give the header's merkle root".into());
        }
        let digest = hash256(&artifact.header);
        if !digest.iter().rev().eq(&hash) {
            return Err("block.hash is not the header's hash".into());
        }
        if !at_most(&digest, &target(artifact.bits())) {
            return Err("the header's hash is above its target".into());
        }
        Ok(artifact)
    }

    /// The merkle root of the coinbase with this extranonce2.
    pub fn merkle_root(&self, extranonce2: &[u8]) -> [u8; 32] {
        let coinbase = [
            &self.coinbase[0][..],
            &self.extranonce1,
            extranonce2,
            &self.coinbase[1],
        ]
        .concat();
        self.branch.iter().fold(hash256(&coinbase), |node, other| {
            hash256(&[node, *other].concat())
        })
    }

    /// The header of a share: the block's, with the share's version, merkle
    /// root, time and nonce.
    pub fn share_header(
        &self,
        extranonce2: &[u8],
        version: u32,
        ntime: u32,
        nonce: u32,
    ) -> [u8; 80] {
        let mut header = self.header;
        header[0..4].copy_from_slice(&version.to_le_bytes());
        header[36..68].copy_from_slice(&self.merkle_root(extranonce2));
        header[68..72].copy_from_slice(&ntime.to_le_bytes());
        header[76..80].copy_from_slice(&nonce.to_le_bytes());
        header
    }

    pub fn version(&self) -> u32 {
        word(&self.header, 0)
    }

    pub fn ntime(&self) -> u32 {
        word(&self.header, 68)
    }

    pub fn bits(&self) -> u32 {
        word(&self.header, 72)
    }

    /// The block's hash, as block explorers show it.
    pub fn hash(&self) -> String {
        let mut hash = hash256(&self.header);
        hash.reverse();
        to_hex(&hash)
    }
}

/// Bitcoin's double SHA-256.
pub fn hash256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(Sha256::digest(data)).into()
}

/// The difficulty a hash (as hashed: little-endian) meets: difficulty 1 is the
/// target 0xffff × 2^208.
pub fn difficulty(hash: &[u8; 32]) -> f64 {
    let value = hash
        .iter()
        .rev()
        .fold(0.0, |value, &byte| value * 256.0 + f64::from(byte));
    65535.0 * 2f64.powi(208) / value.max(1.0)
}

/// The target of a header's bits, little-endian: the mantissa (the low three
/// bytes) times 256 to the power of the exponent (the high byte) less 3.
fn target(bits: u32) -> [u8; 32] {
    let mut target = [0; 32];
    let exponent = (bits >> 24) as usize;
    for (i, &byte) in bits.to_le_bytes()[..3].iter().enumerate() {
        if let Some(at) = (exponent + i).checked_sub(3).filter(|&at| at < 32) {
            target[at] = byte;
        }
    }
    target
}

/// Whether a little-endian hash is at most a little-endian target.
fn at_most(hash: &[u8; 32], target: &[u8; 32]) -> bool {
    hash.iter().rev().le(target.iter().rev())
}

fn word(header: &[u8; 80], at: usize) -> u32 {
    u32::from_le_bytes(header[at..at + 4].try_into().unwrap())
}

/// The value at a dotted path of a JSON document.
fn field<'a>(doc: &'a Value, path: &str) -> Result<&'a Value, String> {
    path.split('.')
        .try_fold(doc, |value, key| value.get(key))
        .ok_or_else(|| format!("{path} is missing"))
}

/// The bytes of a hex string at a dotted path of a JSON document.
fn bytes(doc: &Value, path: &str) -> Result<Vec<u8>, String> {
    field(doc, path)?
        .as_str()
        .and_then(from_hex)
        .ok_or_else(|| format!("{path} is not a hex string"))
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Bytes from hex digits, two a byte; `None` for anything else.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    if !text.len().is_multiple_of(2) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The built-in document, changed by `change`, read again.
    fn changed(change: impl FnOnce(&mut Value)) -> Result<Artifact, String> {
        let mut doc: Value = serde_json::from_str(BLOCK_756951).unwrap();
        change(&mut doc);
        Artifact::parse(&doc.to_string())
    }

    #[test]
    fn the_built_in_block_rebuilds_its_header() {
        let block = Artifact::built_in();
        assert_eq!(block.height, Some(756951));
        assert_eq!(block.extranonce2, [0]);
        assert_eq!(block.branch.len(), 12);
        let rebuilt = block.share_header(
            &block.extranonce2,
            block.version(),
            block.ntime(),
            word(&block.header, 76),
        );
        assert_eq!(rebuilt, block.header);
        assert_eq!(
            block.hash(),
            "0000000000000000000000005d6f06154c8685146aa7bc3dc9843876c9cefd0f"
        );
        assert!(difficulty(&hash256(&block.header)) > 5e19);
        // Another extranonce2 gives another root.
        assert_ne!(block.merkle_root(&[1]), block.merkle_root(&[0]));
    }

    #[test]
    fn inconsistent_documents_are_refused() {
        let error = changed(|doc| doc["coinbase_merkle_branch"][3] = "00".repeat(32).into());
        assert!(error.unwrap_err().contains("merkle root"));
        let error = changed(|doc| doc["replay"]["winning_extranonce2"] = "01".into());
        assert!(error.unwrap_err().contains("merkle root"));
        let error = changed(|doc| doc["replay"]["extranonce2_size"] = 2.into());
        assert!(error.unwrap_err().contains("extranonce2_size"));
        let error = changed(|doc| doc["block"]["hash"] = "11".repeat(32).into());
        assert!(error.unwrap_err().contains("block.hash"));
        let error = changed(|doc| doc["schema_version"] = 2.into());
        assert!(error.unwrap_err().contains("version 1"));
        let error = changed(|doc| {
            doc["replay"].as_object_mut().unwrap().remove("coinbase2");
        });
        assert_eq!(error.unwrap_err(), "replay.coinbase2 is missing");
        // Without its height the block is still read.
        let block = changed(|doc| {
            doc["block"].as_object_mut().unwrap().remove("height");
        });
        assert_eq!(block.unwrap().height, None);
    }

    #[test]
    fn a_header_above_its_target_is_refused() {
        // Another nonce, with the hash it gives as the block's.
        let mut header = Artifact::built_in().header;
        header[76] ^= 1;
        let mut hash = hash256(&header);
        hash.reverse();
        let error = changed(|doc| {
            doc["block"]["header"]["raw_hex"] = to_hex(&header).into();
            doc["block"]["hash"] = to_hex(&hash).into();
        });
        assert_eq!(error.unwrap_err(), "the header's hash is above its target");
    }

    #[test]
    fn bits_give_their_target() {
        // Difficulty 1.
        let one = target(0x1d00_ffff);
        assert_eq!(one[26..29], [0xff, 0xff, 0]);
        assert!(one[..26].iter().chain(&one[29..]).all(|&b| b == 0));
        assert!((difficulty(&one) - 1.0).abs() < 1e-9);
        // An exponent below 3 drops the mantissa's low bytes.
        assert_eq!(target(0x0212_3456)[..2], [0x34, 0x12]);
        assert!(at_most(&[0; 32], &one));
        assert!(!at_most(&[0xff; 32], &one));
    }

    #[test]
    fn hex_is_two_digits_a_byte() {
        assert_eq!(from_hex("00ffA5"), Some(vec![0, 0xff, 0xa5]));
        assert_eq!(to_hex(&[0, 0xff, 0xa5]), "00ffa5");
        for text in ["abc", "+f", "zz", "é0"] {
            assert_eq!(from_hex(text), None, "{text}");
        }
    }
}
