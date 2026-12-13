//! A Stratum V1 pool on threads of the host, serving one solved block
//! ([`Artifact`]) as its only job to every miner that connects: version rolling
//! within [`VERSION_MASK`], the block's extranonce1 and extranonce2 size, any
//! worker authorized, one share difficulty, then the job. Each share is rebuilt
//! and checked, and a share whose header is the block's own is reported.
//!
//! The firmware reaches it through the emulated network like any pool (its
//! settings naming 10.0.2.2, this host); given the block's header, the chips
//! return its nonce as soon as they get its work.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::artifact::{Artifact, difficulty, from_hex, hash256, to_hex};

/// The version bits the miners may roll: 13 to 15.
pub const VERSION_MASK: u32 = 0x0000_e000;
/// The share difficulty.
pub const DIFFICULTY: u64 = 256;

/// The job's id, the only one.
const JOB: &str = "1";

/// Stratum's error codes.
const OTHER: i64 = 20;
const NO_JOB: i64 = 21;
const DUPLICATE: i64 = 22;
const LOW_DIFFICULTY: i64 = 23;
const UNAUTHORIZED: i64 = 24;

struct Pool {
    block: Artifact,
    difficulty: u64,
    /// The shares taken.
    taken: Mutex<HashSet<Share>>,
}

/// What makes a share: its header's fields that the miner chooses.
#[derive(PartialEq, Eq, Hash)]
struct Share {
    extranonce2: Vec<u8>,
    version: u32,
    ntime: u32,
    nonce: u32,
}

/// One miner's connection.
#[derive(Default)]
struct Miner {
    /// The version bits it may roll.
    mask: u32,
    subscribed: bool,
    worker: Option<String>,
}

/// Listens on `listen` (`127.0.0.1:0` for a port of the system's choice) and
/// serves `block` from then on; returns the address listened on.
pub fn start(listen: &str, block: Artifact, difficulty: u64) -> Result<SocketAddr, String> {
    let listener = TcpListener::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let pool = Arc::new(Pool {
        block,
        difficulty,
        taken: Mutex::default(),
    });
    std::thread::Builder::new()
        .name("artifact-pool".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let pool = pool.clone();
                let _ = std::thread::Builder::new()
                    .name("artifact-pool-miner".into())
                    .spawn(move || pool.serve(stream));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(addr)
}

impl Pool {
    /// Answers one miner's lines until it leaves.
    fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        let mut out = stream.try_clone()?;
        let mut miner = Miner::default();
        for line in BufReader::new(stream).lines() {
            let Ok(request) = serde_json::from_str::<Value>(&line?) else {
                continue;
            };
            for message in self.answer(&mut miner, &request) {
                writeln!(out, "{message}")?;
            }
        }
        Ok(())
    }

    /// The messages a request gets back: its reply, then the job once the
    /// miner is subscribed and authorized.
    fn answer(&self, miner: &mut Miner, request: &Value) -> Vec<Value> {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let params = request
            .get("params")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let was_ready = miner.subscribed && miner.worker.is_some();
        let result = match request.get("method").and_then(Value::as_str) {
            Some("mining.configure") => {
                miner.mask = rolling_mask(params);
                Ok(json!({
                    "version-rolling": miner.mask != 0,
                    "version-rolling.mask": format!("{:08x}", miner.mask),
                }))
            }
            Some("mining.subscribe") => {
                miner.subscribed = true;
                Ok(json!([
                    [["mining.set_difficulty", JOB], ["mining.notify", JOB]],
                    to_hex(&self.block.extranonce1),
                    self.block.extranonce2.len(),
                ]))
            }
            Some("mining.authorize") => {
                let worker = params.first().and_then(Value::as_str).unwrap_or_default();
                eprintln!("artifact pool: {worker} authorized");
                miner.worker = Some(worker.to_owned());
                Ok(Value::Bool(true))
            }
            Some("mining.submit") => self.submit(miner, params),
            Some("mining.suggest_difficulty" | "mining.extranonce.subscribe") => {
                Ok(Value::Bool(true))
            }
            _ => Err((OTHER, "unknown method")),
        };
        let mut messages = vec![match result {
            Ok(result) => json!({"id": id, "result": result, "error": null}),
            Err((code, message)) => {
                json!({"id": id, "result": null, "error": [code, message, null]})
            }
        }];
        if !was_ready && miner.subscribed && miner.worker.is_some() {
            messages.extend(self.job(miner));
        }
        messages
    }

    /// The difficulty and the job, its version without the bits the miner rolls.
    fn job(&self, miner: &Miner) -> [Value; 2] {
        let block = &self.block;
        // The previous block's hash goes as the header holds it, each 4-byte
        // word reversed.
        let previous: Vec<u8> = block.header[4..36]
            .chunks(4)
            .flat_map(|word| word.iter().rev().copied())
            .collect();
        let branch: Vec<String> = block.branch.iter().map(|node| to_hex(node)).collect();
        [
            json!({"id": null, "method": "mining.set_difficulty", "params": [self.difficulty]}),
            json!({"id": null, "method": "mining.notify", "params": [
                JOB,
                to_hex(&previous),
                to_hex(&block.coinbase[0]),
                to_hex(&block.coinbase[1]),
                branch,
                format!("{:08x}", block.version() & !miner.mask),
                format!("{:08x}", block.bits()),
                format!("{:08x}", block.ntime()),
                true,
            ]}),
        ]
    }

    /// Checks a share: `[worker, job, extranonce2, ntime, nonce, version bits]`,
    /// the version bits only with version rolling.
    fn submit(&self, miner: &Miner, params: &[Value]) -> Result<Value, (i64, &'static str)> {
        let authorized = miner
            .worker
            .as_deref()
            .ok_or((UNAUTHORIZED, "unauthorized worker"))?;
        let text = |i: usize| params.get(i).and_then(Value::as_str);
        let word = |i: usize| {
            let bytes: [u8; 4] = text(i).and_then(from_hex)?.try_into().ok()?;
            Some(u32::from_be_bytes(bytes))
        };
        if text(1) != Some(JOB) {
            return Err((NO_JOB, "job not found"));
        }
        let extranonce2 = text(2)
            .and_then(from_hex)
            .filter(|e| e.len() == self.block.extranonce2.len())
            .ok_or((OTHER, "malformed extranonce2"))?;
        let (Some(ntime), Some(nonce)) = (word(3), word(4)) else {
            return Err((OTHER, "malformed ntime or nonce"));
        };
        let rolled = match params.get(5) {
            None => 0,
            Some(_) => word(5).ok_or((OTHER, "malformed version bits"))?,
        };
        if rolled & !miner.mask != 0 {
            return Err((OTHER, "version bits outside the mask"));
        }
        let version = (self.block.version() & !miner.mask) | rolled;
        let header = self.block.share_header(&extranonce2, version, ntime, nonce);
        let share = difficulty(&hash256(&header));
        if share < self.difficulty as f64 {
            return Err((LOW_DIFFICULTY, "low difficulty share"));
        }
        if !self.taken.lock().unwrap().insert(Share {
            extranonce2,
            version,
            ntime,
            nonce,
        }) {
            return Err((DUPLICATE, "duplicate share"));
        }
        if header == self.block.header {
            let height = self.block.height.map_or("?".into(), |h| h.to_string());
            eprintln!(
                "artifact pool: {} found block {height} again, {} (share difficulty {share:.4e})",
                text(0).unwrap_or(authorized),
                self.block.hash(),
            );
        }
        Ok(Value::Bool(true))
    }
}

/// The version bits a `mining.configure` lets the miner roll: those of
/// [`VERSION_MASK`] it asks for, none without version rolling.
fn rolling_mask(params: &[Value]) -> u32 {
    let asks = params
        .first()
        .and_then(Value::as_array)
        .is_some_and(|extensions| extensions.iter().any(|e| e == "version-rolling"));
    let mask = params
        .get(1)
        .and_then(|options| options.get("version-rolling.mask"))
        .and_then(Value::as_str)
        .and_then(from_hex)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .map_or(u32::MAX, u32::from_be_bytes);
    if asks { VERSION_MASK & mask } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A miner on the pool: sends a request, reads a line.
    struct Client {
        out: TcpStream,
        lines: std::io::Lines<BufReader<TcpStream>>,
    }

    impl Client {
        fn connect(addr: SocketAddr) -> Self {
            let out = TcpStream::connect(addr).unwrap();
            out.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let lines = BufReader::new(out.try_clone().unwrap()).lines();
            Client { out, lines }
        }

        fn send(&mut self, id: u64, method: &str, params: Value) {
            writeln!(
                self.out,
                "{}",
                json!({"id": id, "method": method, "params": params})
            )
            .unwrap();
        }

        fn read(&mut self) -> Value {
            serde_json::from_str(&self.lines.next().unwrap().unwrap()).unwrap()
        }

        /// The error code of the reply to a share, or `None` once taken.
        fn submit(&mut self, id: u64, share: [&str; 6]) -> Option<i64> {
            self.send(id, "mining.submit", json!(share));
            let reply = self.read();
            assert_eq!(reply["id"], id);
            reply["error"][0].as_i64()
        }
    }

    #[test]
    fn serves_its_block_and_takes_it_back() {
        let block = Artifact::built_in();
        let addr = start("127.0.0.1:0", block.clone(), DIFFICULTY).unwrap();
        let mut miner = Client::connect(addr);
        miner.send(
            1,
            "mining.configure",
            json!([["version-rolling"], {"version-rolling.mask": "1fffe000"}]),
        );
        assert_eq!(miner.read()["result"]["version-rolling.mask"], "0000e000");
        miner.send(2, "mining.subscribe", json!(["bitaxe"]));
        assert_eq!(
            miner.read()["result"].as_array().unwrap()[1..],
            [json!("00000000"), json!(1)]
        );
        // A share before the authorization.
        assert_eq!(
            miner.submit(3, ["emu", "1", "00", "633b8c2d", "c1230f8c", "00000000"]),
            Some(24)
        );
        miner.send(4, "mining.authorize", json!(["emu", "x"]));
        assert_eq!(miner.read()["result"], true);
        assert_eq!(miner.read()["params"], json!([DIFFICULTY]));
        let job = miner.read()["params"].as_array().unwrap().clone();
        assert_eq!(job[0], JOB);
        assert_eq!(
            job[1],
            "678d915465fc1016ddb5acc9e1306db4da9451c200050da00000000000000000"
        );
        assert_eq!(job[2], to_hex(&block.coinbase[0]));
        assert_eq!(job[3], to_hex(&block.coinbase[1]));
        assert_eq!(job[4].as_array().unwrap().len(), 12);
        assert_eq!(
            job[4][0],
            "9635766aeb70c097e21e61fdb5a441d29a85d202475de95f27ef72f9123fd125"
        );
        assert_eq!(
            job[5..8],
            [json!("20400000"), json!("1708f9ae"), json!("633b8c2d")]
        );
        assert_eq!(job[8], true);

        // The block itself, then the same share again.
        let winning = ["emu", "1", "00", "633b8c2d", "c1230f8c", "00000000"];
        assert_eq!(miner.submit(5, winning), None);
        assert_eq!(miner.submit(6, winning), Some(DUPLICATE));
        // Another nonce, another job, bits outside the mask, a short extranonce2.
        assert_eq!(
            miner.submit(7, ["emu", "1", "00", "633b8c2d", "c1230f8d", "00000000"]),
            Some(LOW_DIFFICULTY)
        );
        assert_eq!(
            miner.submit(8, ["emu", "2", "00", "633b8c2d", "c1230f8c", "00000000"]),
            Some(NO_JOB)
        );
        assert_eq!(
            miner.submit(9, ["emu", "1", "00", "633b8c2d", "c1230f8c", "00010000"]),
            Some(OTHER)
        );
        assert_eq!(
            miner.submit(10, ["emu", "1", "", "633b8c2d", "c1230f8c", "00000000"]),
            Some(OTHER)
        );
    }

    #[test]
    fn the_job_leaves_the_rolled_bits_to_the_miner() {
        let mut block = Artifact::built_in();
        // Version bit 15 set, as a miner rolling it would have found the block.
        block.header[1] |= 0x80;
        let pool = Pool {
            block,
            difficulty: DIFFICULTY,
            taken: Mutex::default(),
        };
        let rolling = Miner {
            mask: VERSION_MASK,
            ..Miner::default()
        };
        assert_eq!(pool.job(&rolling)[1]["params"][5], "20400000");
        assert_eq!(pool.job(&Miner::default())[1]["params"][5], "20408000");
    }

    #[test]
    fn configure_grants_the_bits_asked_for_within_the_mask() {
        let mask = |params: Value| rolling_mask(params.as_array().unwrap());
        assert_eq!(
            mask(json!([["version-rolling"], {"version-rolling.mask": "ffffffff"}])),
            0xe000
        );
        assert_eq!(
            mask(json!([["version-rolling"], {"version-rolling.mask": "00006000"}])),
            0x6000
        );
        assert_eq!(mask(json!([["version-rolling"], {}])), 0xe000);
        assert_eq!(
            mask(json!([["minimum-difficulty"], {"version-rolling.mask": "ffffffff"}])),
            0
        );
    }
}
