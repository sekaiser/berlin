//! Bounded HTTPS calls to documented LinkedIn endpoints. No redirect following.
use super::*;
use serde_json::Value;
use std::{collections::BTreeMap, fs::File, io::Read, path::Path, process::Command};

pub(super) struct Request<'a> {
    pub method: &'a str,
    pub url: Url,
    pub bearer: Option<&'a str>,
    pub content_type: &'a str,
    pub version: Option<&'a str>,
    pub body: Option<&'a [u8]>,
}
pub(super) struct Response {
    pub status: u16,
    pub body: Value,
    pub headers: BTreeMap<String, String>,
}
pub(super) trait Transport {
    fn send(&mut self, request: Request<'_>) -> Result<Response, Error>;
}
pub(super) struct Curl;
pub(super) fn endpoint(path: &str) -> Result<Url, Error> {
    Ok(Url::parse(&format!("https://api.linkedin.com{path}"))?)
}
pub(super) fn allowed_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && allowed_endpoint(url.host_str(), url.path())
}

fn allowed_endpoint(host: Option<&str>, path: &str) -> bool {
    match host {
        Some("api.linkedin.com") => {
            ["/v2/userinfo", "/rest/posts", "/rest/images"].contains(&path)
                || [
                    "/rest/posts/",
                    "/rest/organizationAuthorizations/",
                    "/rest/organizations/",
                ]
                .into_iter()
                .any(|prefix| path.starts_with(prefix))
        }
        Some("www.linkedin.com") => {
            path == "/oauth/v2/accessToken" || path.starts_with("/dms-uploads/")
        }
        _ => false,
    }
}
fn quote(value: &str) -> Result<String, Error> {
    if value.chars().any(char::is_control) {
        bail!("invalid HTTP configuration value");
    }
    Ok(value.replace('\\', "\\\\").replace('"', "\\\""))
}
impl Transport for Curl {
    fn send(&mut self, request: Request<'_>) -> Result<Response, Error> {
        send_request(Command::new("curl"), request)
    }
}

fn send_request(mut command: Command, request: Request<'_>) -> Result<Response, Error> {
    let config = request_configuration(&request)?;
    let payload = request_payload(request.body)?;
    let output = tempfile::NamedTempFile::new()?;
    let headers = tempfile::NamedTempFile::new()?;
    configure_linkedin_command(
        &mut command,
        request.method,
        output.path(),
        headers.path(),
        request.body.map(|_| payload.path()),
    );
    let status = super::super::curl::status(
        &mut command,
        &config,
        "LinkedIn delivery requires curl",
        "LinkedIn request did not return a complete response",
    )?;
    let body = super::super::curl::body(
        output.path(),
        8 * 1024 * 1024,
        "LinkedIn response exceeds size limit",
    )?;
    let headers = read_headers(headers.path())?;
    Ok(Response {
        status,
        body,
        headers,
    })
}

fn request_configuration(request: &Request<'_>) -> Result<String, Error> {
    if !allowed_url(&request.url) || !matches!(request.method, "GET" | "POST" | "PUT") {
        bail!("refusing an unsupported LinkedIn endpoint");
    }
    let mut config = format!(
        "url = \"{}\"\nheader = \"Content-Type: {}\"\n",
        quote(request.url.as_str())?,
        quote(request.content_type)?
    );
    if let Some(token) = request.bearer {
        append_authorization(&mut config, token)?;
    }
    if let Some(v) = request.version {
        super::version(v)?;
        config.push_str(&format!(
            "header = \"Linkedin-Version: {v}\"\nheader = \"X-Restli-Protocol-Version: 2.0.0\"\n"
        ));
    }
    Ok(config)
}

fn append_authorization(config: &mut String, token: &str) -> Result<(), Error> {
    if token.is_empty() || token.len() > 16384 {
        bail!("invalid LinkedIn credential");
    }
    config.push_str(&format!(
        "header = \"Authorization: Bearer {}\"\n",
        quote(token)?
    ));
    Ok(())
}

fn request_payload(body: Option<&[u8]>) -> Result<tempfile::NamedTempFile, Error> {
    if body.is_some_and(|body| body.len() > 10 * 1024 * 1024) {
        bail!("LinkedIn request exceeds 10 MiB");
    }
    super::super::curl::payload(body)
}

fn configure_linkedin_command(
    command: &mut Command,
    method: &str,
    output: &Path,
    headers: &Path,
    payload: Option<&Path>,
) {
    command
        .args([
            "-q",
            "--silent",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "--connect-timeout",
            "10",
            "--max-filesize",
            "8388608",
            "--request",
            method,
            "--config",
            "-",
            "--output",
        ])
        .arg(output)
        .arg("--dump-header")
        .arg(headers)
        .args(["--write-out", "%{http_code}"]);
    if let Some(payload) = payload {
        command
            .arg("--data-binary")
            .arg(format!("@{}", payload.display()));
    }
}
fn read_headers(headers: &Path) -> Result<BTreeMap<String, String>, Error> {
    let mut head = String::new();
    File::open(headers)?
        .take(64 * 1024 + 1)
        .read_to_string(&mut head)?;
    if head.len() > 64 * 1024 {
        bail!("LinkedIn headers exceed size limit");
    }
    Ok(response_headers(&head))
}

fn response_headers(head: &str) -> BTreeMap<String, String> {
    // Each HTTP status starts a fresh response block (e.g. 100 Continue).
    let mut values = BTreeMap::new();
    for line in head.lines() {
        if line.starts_with("HTTP/") {
            values.clear();
        } else if let Some((k, v)) = line.split_once(':') {
            values.insert(k.to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    values
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_final_http_headers_without_using_a_network() {
        let response = send_request(
            super::super::super::curl::canned_response(),
            Request {
                method: "POST",
                url: endpoint("/rest/posts").unwrap(),
                bearer: Some("example-token"),
                version: Some(API_VERSION),
                content_type: "application/json",
                body: Some(br#"{"message":"example"}"#),
            },
        )
        .unwrap();
        assert_eq!(response.status, 201);
        assert_eq!(response.body["ok"], true);
        assert_eq!(response.headers.get("x-example").unwrap(), "accepted");
    }
}
