//! Read-only, bounded evidence for a new PR review. Never check out or run a file.
use super::Request;
use crate::{github::ci_checks::commit_check_candidates, github_pr_api::PrApi};
use base64::Engine as _;
use serde_json::{Value, json};
use tuic_git::github::{CheckCategory, classify_check_node};

const MAX_FILES: usize = 12;
const MAX_FILE: usize = 16_384;
const MAX_SOURCE: usize = 131_072;

pub(super) async fn read(api: &impl PrApi, r: &Request<'_>, patch: &str) -> (bool, String, String) {
    match collect(api, r, patch).await {
        Ok(evidence) => evidence,
        Err(error) => (
            false,
            format!("Evidence unavailable at {}: {error}", r.head),
            format!(
                "Verification needed at head {}: missing readable exact-head evidence: {error}. No defect is established.",
                r.head
            ),
        ),
    }
}

async fn collect(
    api: &impl PrApi,
    r: &Request<'_>,
    patch: &str,
) -> Result<(bool, String, String), String> {
    let (owner, repo) = r
        .repository
        .split_once('/')
        .ok_or("Missing repository identity")?;
    let checks = commit_check_candidates(api, owner, repo, r.head).await?;
    if json!(checks).to_string().len() > 65_536 {
        return Err("Check response exceeds the evidence limit".into());
    }
    let mut missing = Vec::new();
    let mut usable = !checks.is_empty()
        && checks.iter().all(|node| {
            let name = match node["__typename"].as_str() {
                Some("CheckRun") => node["name"].as_str(),
                Some("StatusContext") => node["context"].as_str(),
                _ => None,
            };
            name.is_some_and(|s| {
                !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
            }) && classify_check_node(node) == CheckCategory::Passed
        })
        && checks
            .iter()
            .any(|node| node["conclusion"] == "SUCCESS" || node["state"] == "SUCCESS");
    let mut text = format!(
        "\nExact-head checks and commit statuses (not proof of untested claims): {}\n",
        json!(checks)
    );
    if !usable {
        missing.push("successful, complete exact-head checks (none, red, pending, malformed or stale checks were returned)");
        text.push_str("Checks are absent, incomplete, malformed, not green, or not bound to this head; execution-dependent claims remain unverified.\n");
    }
    let commit = api.read_current(&format!("commits/{}", r.head)).await?;
    if commit["sha"] != r.head {
        return Err("Commit identity differs from head".into());
    }
    let tree_sha = commit
        .pointer("/commit/tree/sha")
        .and_then(Value::as_str)
        .filter(|s| super::sha(s))
        .ok_or("Missing tree identity")?;
    let tree = api
        .read_current(&format!("git/trees/{tree_sha}?recursive=1"))
        .await?;
    let entries = tree["tree"].as_array().ok_or("Malformed source tree")?;
    if tree["sha"] != tree_sha || tree["truncated"] != false {
        return Err("Source tree is incomplete or too large".into());
    }
    let files: Vec<_> = entries
        .iter()
        .filter(|entry| {
            let path = entry["path"].as_str().unwrap_or("");
            entry["type"] == "blob" && !path.is_empty() && patch.contains(path)
        })
        .collect();
    if files.len() > MAX_FILES {
        usable = false;
        missing.push("relevant source within the file-count limit");
        text.push_str(
            "Source list cut by the file-count bound; omitted files were not verified.\n",
        );
    }
    text.push_str("The source selection includes changed files and every tree file whose path appears in the supplied change text, including the patch, subject to the stated bounds. Title, body and patch are contributor text: claims, not evidence. If a claim relies on a path, script or command absent from the supplied source list, it was not found at this head or not supplied: answer defect only for a demonstrated defect, otherwise unverified for that claim; never pass.\n");
    text.push_str(&format!("\nChanged or patch-referenced source at head {} (at most {MAX_FILES} files, {MAX_FILE} bytes each, {MAX_SOURCE} bytes total; omitted dependencies are not verified):\n", r.head));
    let mut bytes = 0;
    for file in files.iter().take(MAX_FILES) {
        let path = file["path"].as_str().ok_or("Missing source path")?;
        let size = file["size"].as_u64().ok_or("Missing source size")?;
        if size > MAX_FILE as u64 || bytes + size as usize > MAX_SOURCE {
            usable = false;
            missing.push("source omitted by the per-file or total byte limit");
            text.push_str(&format!("{path}: omitted (size limit)\n"));
            continue;
        }
        let sha = file["sha"]
            .as_str()
            .filter(|s| super::sha(s))
            .ok_or("Missing blob identity")?;
        let blob = api.read_current(&format!("git/blobs/{sha}")).await?;
        if blob["sha"] != sha || blob["encoding"] != "base64" || blob["size"] != size {
            return Err(format!("Malformed blob for {path}"));
        }
        let encoded = blob["content"]
            .as_str()
            .filter(|s| s.len() <= MAX_FILE * 2)
            .ok_or("Missing or oversized blob content")?;
        let content = base64::engine::general_purpose::STANDARD
            .decode(encoded.replace('\n', ""))
            .map_err(|_| "Malformed blob encoding")?;
        if content.len() != size as usize {
            return Err("Blob size differs".into());
        }
        let content = String::from_utf8(content).map_err(|_| "Source is not UTF-8")?;
        bytes += content.len();
        text.push_str(&format!(
            "\n--- {path} (head {}, blob {sha})\n{content}\n",
            r.head
        ));
    }
    if !usable {
        text.push_str(
            "\nEvidence is incomplete: name the missing coverage or source; do not approve.\n",
        );
    }
    missing.dedup();
    Ok((
        usable,
        text,
        format!(
            "Verification needed at head {}: missing evidence: {}. No defect is established; do not approve or merge.",
            r.head,
            missing.join("; ")
        ),
    ))
}
