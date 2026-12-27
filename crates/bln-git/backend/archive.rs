//! A deterministic ustar stream of the selected regular files. Building from
//! captured bytes avoids invoking checkout filters and export-subst expansion.
use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};

use crate::{Content, File};

pub(super) fn tar(files: &BTreeMap<String, File>) -> Result<Vec<u8>> {
    // At most the selected blob budget + 1 KiB of header/padding per file.
    let mut result = Vec::new();
    for (name, file) in files {
        let bytes = match &file.content {
            Content::Text(text) => text.as_bytes(),
            Content::Binary(data) => data.as_slice(),
            Content::Submodule | Content::Symlink | Content::Lfs => continue,
            Content::Large => bail!("snapshot exceeds the per-file limit at {name}"),
        };
        let header = header(name, bytes.len(), file.mode == "100755")?;
        result.extend_from_slice(&header);
        result.extend_from_slice(bytes);
        result.resize(result.len().next_multiple_of(512), 0);
    }
    result.extend_from_slice(&[0; 1024]);
    Ok(result)
}

fn header(path: &str, len: usize, executable: bool) -> Result<[u8; 512]> {
    let (prefix, name) = split(path)?;
    let mut h = [0; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    h[100..107].copy_from_slice(if executable { b"0000755" } else { b"0000644" });
    h[108..115].fill(b'0');
    h[116..123].fill(b'0');
    h[124..135].copy_from_slice(format!("{len:011o}").as_bytes());
    h[136..147].fill(b'0');
    h[148..156].fill(b' ');
    h[156] = b'0';
    h[257..265].copy_from_slice(b"ustar\x0000");
    let sum = h.iter().copied().map(u32::from).sum::<u32>();
    h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    h[154] = 0;
    Ok(h)
}

fn split(path: &str) -> Result<(&str, &str)> {
    if path.len() <= 100 {
        return Ok(("", path));
    }
    path.rmatch_indices('/')
        .map(|(i, _)| (&path[..i], &path[i + 1..]))
        .find(|(prefix, name)| prefix.len() <= 155 && name.len() <= 100)
        .context("snapshot path exceeds the ustar name/prefix limits")
}
