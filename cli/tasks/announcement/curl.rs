//! Shared process and response handling for the channel transports.
use anyhow::{Context, Error, bail};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
};

pub(super) fn payload(body: Option<&[u8]>) -> Result<tempfile::NamedTempFile, Error> {
    let mut file = tempfile::NamedTempFile::new()?;
    if let Some(body) = body {
        file.write_all(body)?;
        file.flush()?;
    }
    Ok(file)
}

pub(super) fn status(
    command: &mut Command,
    config: &str,
    spawn_error: &'static str,
    response_error: &'static str,
) -> Result<u16, Error> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(spawn_error)?;
    send_config(&mut child, config)?;
    let response = child.wait_with_output()?;
    if !response.status.success() {
        bail!(response_error);
    }
    parse_status(response.stdout)
}

fn send_config(child: &mut Child, config: &str) -> Result<(), Error> {
    child
        .stdin
        .take()
        .context("missing curl stdin")?
        .write_all(config.as_bytes())?;
    Ok(())
}

fn parse_status(bytes: Vec<u8>) -> Result<u16, Error> {
    Ok(String::from_utf8(bytes)?.parse()?)
}

pub(super) fn body(path: &Path, limit: u64, limit_error: &'static str) -> Result<Value, Error> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        bail!(limit_error);
    }
    Ok(serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[cfg(all(test, unix))]
pub(super) fn canned_response() -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", r#"
        set -eu
        cat >/dev/null
        while [ "$#" -gt 0 ]; do
            case "$1" in
                --output)
                    printf '%s' '{"ok":true}' > "$2"
                    shift 2 ;;
                --dump-header)
                    printf 'HTTP/1.1 100 Continue\r\nX-Example: interim\r\n\r\nHTTP/1.1 201 Created\r\nX-Example: accepted\r\n' > "$2"
                    shift 2 ;;
                --data-binary)
                    test -s "${2#@}"
                    shift 2 ;;
                *)
                    shift ;;
            esac
        done
        printf '201'
    "#, "curl-fixture"]);
    command
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn status_uses_the_process_exit_and_supplies_the_config_on_stdin() {
        let mut valid = Command::new("sh");
        valid.args([
            "-c",
            "read config && test \"$config\" = 'header = sample' && printf 201",
        ]);
        assert_eq!(
            status(
                &mut valid,
                "header = sample\n",
                "spawn failed",
                "incomplete response"
            )
            .unwrap(),
            201
        );

        let mut failed = Command::new("sh");
        failed.args(["-c", "cat >/dev/null; printf 201; exit 1"]);
        assert_eq!(
            status(&mut failed, "", "spawn failed", "incomplete response")
                .unwrap_err()
                .to_string(),
            "incomplete response"
        );
    }

    #[test]
    fn responses_keep_json_and_refuse_over_budget_bytes() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(br#"{"ok":true}"#).unwrap();
        assert_eq!(body(file.path(), 11, "too large").unwrap()["ok"], true);
        assert_eq!(
            body(file.path(), 10, "too large").unwrap_err().to_string(),
            "too large"
        );
    }
}
