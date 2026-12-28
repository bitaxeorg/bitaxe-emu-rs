//! GitHub Actions artifacts: the latest run of a workflow on a branch that
//! holds a given artifact, its download, and files of the repository at the
//! run's commit.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

const API: &str = "https://api.github.com";
/// Workflow runs looked at for an artifact, newest first.
const RUNS: usize = 20;
/// Before the name of an artifact whose board has not run the firmware yet: esp-miner-rs keeps
/// these out of its releases.
const UNTESTED: &str = "untested-";

pub struct Github {
    agent: ureq::Agent,
    token: Option<String>,
}

/// A workflow run.
#[derive(Clone, Debug)]
pub struct Run {
    pub id: u64,
    pub sha: String,
    /// Creation date, `YYYY-MM-DD`.
    pub date: String,
}

/// The token for the API: `GH_TOKEN`, `GITHUB_TOKEN`, else the one of the
/// GitHub CLI (`gh auth token`).
fn token() -> Option<String> {
    for var in ["GH_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(token) = std::env::var(var)
            && !token.trim().is_empty()
        {
            return Some(token.trim().to_string());
        }
    }
    let out = Command::new("gh").args(["auth", "token"]).output().ok()?;
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !token.is_empty()).then_some(token)
}

/// The id of `artifact` in a run's list of artifacts, under this name first, else as an untested
/// one.
fn artifact_id(list: &Value, artifact: &str) -> Option<u64> {
    let named = |name: &str| {
        list["artifacts"]
            .as_array()?
            .iter()
            .find(|a| a["name"] == name && a["expired"] == false)?["id"]
            .as_u64()
    };
    named(artifact).or_else(|| named(&format!("{UNTESTED}{artifact}")))
}

impl Github {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(300)))
            .user_agent("bitaxe-emu")
            .build()
            .into();
        Github {
            agent,
            token: token(),
        }
    }

    fn get(&self, url: &str, accept: &str) -> Result<Vec<u8>, String> {
        let mut request = self
            .agent
            .get(url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(|e| format!("{url}: {e}"))?;
        response
            .body_mut()
            .with_config()
            .limit(1 << 30)
            .read_to_vec()
            .map_err(|e| format!("{url}: {e}"))
    }

    fn json(&self, path: &str) -> Result<Value, String> {
        let bytes = self.get(&format!("{API}{path}"), "application/vnd.github+json")?;
        serde_json::from_slice(&bytes).map_err(|e| format!("{API}{path}: {e}"))
    }

    /// The newest run of `workflow` pushed to `branch` that holds `artifact`,
    /// under this name or as an untested one, with the artifact's id.
    pub fn latest_artifact(
        &self,
        repo: &str,
        workflow: &str,
        branch: &str,
        artifact: &str,
    ) -> Result<(Run, u64), String> {
        let runs = self.json(&format!(
            "/repos/{repo}/actions/workflows/{workflow}/runs?branch={branch}&event=push&status=completed&per_page={RUNS}"
        ))?;
        for run in runs["workflow_runs"].as_array().into_iter().flatten() {
            let Some(id) = run["id"].as_u64() else {
                continue;
            };
            let artifacts = self.json(&format!(
                "/repos/{repo}/actions/runs/{id}/artifacts?per_page=100"
            ))?;
            if let Some(artifact_id) = artifact_id(&artifacts, artifact) {
                let run = Run {
                    id,
                    sha: run["head_sha"].as_str().unwrap_or_default().to_string(),
                    date: run["created_at"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(10)
                        .collect(),
                };
                return Ok((run, artifact_id));
            }
        }
        Err(format!(
            "no {artifact} artifact in the last {RUNS} runs of {repo} {workflow} on {branch}"
        ))
    }

    /// The zip of an artifact. GitHub serves them to authenticated clients
    /// only.
    pub fn download_artifact(&self, repo: &str, id: u64) -> Result<Vec<u8>, String> {
        if self.token.is_none() {
            return Err(
                "downloading a CI artifact needs a GitHub token: set GH_TOKEN, or log in with `gh auth login`"
                    .into(),
            );
        }
        self.get(
            &format!("{API}/repos/{repo}/actions/artifacts/{id}/zip"),
            "application/vnd.github+json",
        )
    }

    /// The tag of release `tag` of `repo` (the newest one for "latest"), with
    /// the name and download address of each of its files.
    pub fn release(
        &self,
        repo: &str,
        tag: &str,
    ) -> Result<(String, Vec<(String, String)>), String> {
        let path = if tag == "latest" {
            format!("/repos/{repo}/releases/latest")
        } else {
            format!("/repos/{repo}/releases/tags/{tag}")
        };
        let release = self.json(&path)?;
        let tag = release["tag_name"]
            .as_str()
            .ok_or_else(|| format!("{repo}: no release {tag}"))?
            .to_string();
        let assets = release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some((
                    a["name"].as_str()?.to_string(),
                    a["browser_download_url"].as_str()?.to_string(),
                ))
            })
            .collect();
        Ok((tag, assets))
    }

    /// A file at `url` (a release file, which needs no token).
    pub fn download(&self, url: &str) -> Result<Vec<u8>, String> {
        self.get(url, "application/octet-stream")
    }

    /// A file of the repository at commit `sha`.
    pub fn file(&self, repo: &str, sha: &str, path: &str) -> Result<Vec<u8>, String> {
        self.get(
            &format!("{API}/repos/{repo}/contents/{path}?ref={sha}"),
            "application/vnd.github.raw",
        )
    }
}

/// Extracts the files of `zip` under `dir`.
pub fn unzip(zip: &[u8], dir: &Path) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| format!("artifact: {e}"))?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("artifact: {e}"))?;
        let Some(name) = file.enclosed_name() else {
            continue;
        };
        let path = dir.join(name);
        if file.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut out =
            std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        std::io::copy(&mut file, &mut out).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Where downloaded firmware is kept: `$XDG_CACHE_HOME/bitaxe-emu`, else
/// `~/.cache/bitaxe-emu`.
pub fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("bitaxe-emu")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tested_and_untested_artifacts() {
        let list = serde_json::json!({ "artifacts": [
            { "id": 1, "name": "untested-esp-miner-rs-nerdqaxe-plus-plus", "expired": false },
            { "id": 2, "name": "untested-esp-miner-rs-nerdqaxe-plus", "expired": false },
            { "id": 3, "name": "untested-esp-miner-rs-nerdaxe", "expired": false },
            { "id": 4, "name": "esp-miner-rs-nerdaxe", "expired": false },
            { "id": 5, "name": "esp-miner-rs-bitaxe-601", "expired": true },
        ]});
        assert_eq!(artifact_id(&list, "esp-miner-rs-nerdqaxe-plus"), Some(2));
        assert_eq!(
            artifact_id(&list, "esp-miner-rs-nerdqaxe-plus-plus"),
            Some(1)
        );
        assert_eq!(artifact_id(&list, "esp-miner-rs-nerdaxe"), Some(4));
        assert_eq!(artifact_id(&list, "esp-miner-rs-bitaxe-601"), None);
        assert_eq!(artifact_id(&list, "esp-miner-rs-bitaxe-602"), None);
    }
}
