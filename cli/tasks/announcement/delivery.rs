//! DEV draft delivery only. Credentials and remote response bodies never enter state.
use super::*;
use serde_json::Value;
use std::process::Command;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Event {
    pub review: String,
    pub state: String,
    pub at_unix_seconds: u64,
    pub remote_id: Option<u64>,
    pub url: Option<Url>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkedin: Option<super::linkedin::Attempt>,
}
impl Event {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        release::validate_id(&self.review)?;
        match &self.linkedin {
            Some(attempt) => self.validate_linkedin_attempt(attempt),
            None => self.validate_dev_attempt(),
        }
    }

    fn validate_linkedin_attempt(&self, attempt: &super::linkedin::Attempt) -> Result<(), Error> {
        self.validate_linkedin_state(attempt)?;
        if let Some(image) = &attempt.image_urn {
            super::linkedin::urn(image, "urn:li:image:")?;
        }
        self.validate_linkedin_outcome(attempt)
    }

    fn validate_linkedin_state(&self, attempt: &super::linkedin::Attempt) -> Result<(), Error> {
        attempt.target.validate()?;
        if self.remote_id.is_some()
            || !matches!(
                self.state.as_str(),
                "started"
                    | "submitting"
                    | "unknown"
                    | "rejected"
                    | "submitted"
                    | "reconciled"
                    | "reported"
            )
        {
            bail!("invalid LinkedIn delivery state");
        }
        Ok(())
    }

    fn validate_linkedin_outcome(&self, attempt: &super::linkedin::Attempt) -> Result<(), Error> {
        let complete = self.settled();
        if complete != attempt.post_urn.is_some() || complete != self.url.is_some() {
            bail!("invalid LinkedIn delivery outcome");
        }
        if let Some(id) = &attempt.post_urn
            && self.url.as_ref() != Some(&super::linkedin::post_url(id)?)
        {
            bail!("LinkedIn post URL/URN mismatch");
        }
        Ok(())
    }

    fn validate_dev_attempt(&self) -> Result<(), Error> {
        if !matches!(
            self.state.as_str(),
            "started" | "unknown" | "rejected" | "draft_created" | "reconciled"
        ) {
            bail!("unknown delivery state");
        }
        let complete = matches!(self.state.as_str(), "draft_created" | "reconciled");
        if complete != self.remote_id.is_some()
            || self.remote_id == Some(0)
            || complete != self.url.is_some()
        {
            bail!("invalid DEV delivery outcome");
        }
        if self
            .url
            .as_ref()
            .is_some_and(|url| !valid_dev_draft_url(url))
        {
            bail!("invalid DEV draft URL");
        }
        Ok(())
    }

    pub(crate) fn settled(&self) -> bool {
        matches!(
            self.state.as_str(),
            "draft_created" | "submitted" | "reconciled" | "reported"
        )
    }
    pub(crate) fn matches_snapshot(&self, snapshot: &Snapshot) -> Result<(), Error> {
        snapshot.validate()?;
        if self.review != snapshot.id()? {
            bail!("delivery approval mismatch");
        }
        match &self.linkedin {
            Some(a)
                if snapshot.channel == Channel::LinkedIn
                    && snapshot.linkedin.as_ref() == Some(&a.target) =>
            {
                self.matches_linkedin_media(snapshot.image.is_some(), a.image_urn.is_some())?;
            }
            None if snapshot.channel == Channel::DevTo => {}
            _ => bail!("delivery channel or member differs from the approval"),
        }
        Ok(())
    }
    fn matches_linkedin_media(&self, approved: bool, uploaded: bool) -> Result<(), Error> {
        let submitting = [
            "submitting",
            "unknown",
            "submitted",
            "reconciled",
            "reported",
        ]
        .contains(&self.state.as_str());
        if (!approved && uploaded) || (submitting && approved != uploaded) {
            bail!("LinkedIn media differs from the approval");
        }
        Ok(())
    }

    pub(crate) fn follows(&self, previous: Option<&Self>) -> bool {
        let Some(old) = previous else {
            return self.state == "started";
        };
        if old.review != self.review
            || old.linkedin.as_ref().map(|a| &a.target) != self.linkedin.as_ref().map(|a| &a.target)
        {
            return false;
        }
        if old.state == "rejected" {
            return self.state == "started";
        }
        match &self.linkedin {
            Some(current) => self.follows_linkedin(old, current),
            None => self.follows_dev(old),
        }
    }

    fn follows_linkedin(&self, old: &Self, current: &super::linkedin::Attempt) -> bool {
        let valid = matches!(
            (old.state.as_str(), self.state.as_str()),
            ("started", "submitting" | "rejected")
                | (
                    "submitting",
                    "submitted" | "unknown" | "rejected" | "reconciled" | "reported"
                )
                | ("unknown", "reconciled" | "reported")
        );
        valid
            && (old.state == "started"
                || old
                    .linkedin
                    .as_ref()
                    .is_some_and(|old| old.image_urn == current.image_urn))
    }

    fn follows_dev(&self, old: &Self) -> bool {
        matches!(
            (old.state.as_str(), self.state.as_str()),
            (
                "started",
                "unknown" | "rejected" | "draft_created" | "reconciled"
            ) | ("unknown", "reconciled")
        )
    }

    pub(crate) fn publication(&self) -> Option<super::Publication> {
        if self.linkedin.is_none() || !self.settled() {
            return None;
        }
        let evidence = match self.state.as_str() {
            "reported" => super::Evidence::UserReported,
            "reconciled" => super::Evidence::ApiVerified,
            _ => super::Evidence::ApiAcknowledged,
        };
        Some(super::Publication {
            schema_version: if self.state == "reported" { 1 } else { 2 },
            review_id: self.review.clone(),
            post_url: self.url.clone().unwrap(),
            evidence,
            recorded_at_unix_seconds: self.at_unix_seconds,
        })
    }
}
fn valid_dev_draft_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("dev.to")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

pub(super) struct Response {
    pub status: u16,
    pub body: Value,
}
pub(super) trait Transport {
    fn request(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<Response, Error>;
}
struct Curl {
    token: String,
}
impl Curl {
    fn from_env(name: &str) -> Result<Self, Error> {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            bail!("invalid token environment variable name");
        }
        let token = std::env::var(name).context("DEV API key environment variable is missing")?;
        if token.is_empty() || token.len() > 4096 || token.chars().any(char::is_control) {
            bail!("invalid DEV API key");
        }
        Ok(Self { token })
    }
}
impl Transport for Curl {
    fn request(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<Response, Error> {
        self.request_with(Command::new("curl"), method, path, body)
    }
}

impl Curl {
    fn request_with(
        &self,
        mut command: Command,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<Response, Error> {
        validate_dev_endpoint(path)?;
        let payload = curl::payload(body.map(str::as_bytes))?;
        let output = tempfile::NamedTempFile::new()?;
        configure_dev_command(
            &mut command,
            method,
            path,
            output.path(),
            body.map(|_| payload.path()),
        );
        let token = self.token.replace('\\', "\\\\").replace('"', "\\\"");
        let status = curl::status(
            &mut command,
            &format!("header = \"api-key: {token}\"\n"),
            "DEV delivery requires curl",
            "DEV request did not return a complete response",
        )?;
        let body = curl::body(
            output.path(),
            2 * 1024 * 1024,
            "DEV response exceeds size limit",
        )?;
        Ok(Response { status, body })
    }
}

fn validate_dev_endpoint(path: &str) -> Result<(), Error> {
    if !path.starts_with("/api/")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_".contains(&b))
    {
        bail!("invalid DEV endpoint");
    }
    Ok(())
}

fn configure_dev_command(
    command: &mut Command,
    method: &str,
    path: &str,
    output: &Path,
    input: Option<&Path>,
) {
    command
        .args([
            "-q",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "--connect-timeout",
            "10",
            "--max-filesize",
            "2097152",
            "--request",
            method,
            "--url",
            &format!("https://dev.to{path}"),
            "--header",
            "Accept: application/vnd.forem.api-v1+json",
            "--header",
            "Content-Type: application/json",
            "--output",
        ])
        .arg(output)
        .args(["--write-out", "%{http_code}", "--config", "-"]);
    if let Some(input) = input {
        command
            .arg("--data-binary")
            .arg(format!("@{}", input.display()));
    }
}

#[cfg(all(test, unix))]
#[test]
fn curl_transport_forwards_post_data_and_reads_the_bounded_response() {
    let curl = Curl {
        token: "example-token".into(),
    };
    let response = curl
        .request_with(
            super::curl::canned_response(),
            "POST",
            "/api/articles",
            Some(r#"{"article":{"published":false}}"#),
        )
        .unwrap();
    assert_eq!(response.status, 201);
    assert_eq!(response.body["ok"], true);
}

fn owner(transport: &mut impl Transport, snapshot: &Snapshot) -> Result<(), Error> {
    let response = transport.request("GET", "/api/users/me", None)?;
    if response.status != 200
        || response.body["username"].as_str() != Some(snapshot.account.as_str())
    {
        bail!("DEV authenticated username must match the approved --account");
    }
    Ok(())
}
fn draft(snapshot: &Snapshot, id: u64, url: &str) -> Result<Event, Error> {
    let event = Event {
        review: snapshot.id()?,
        state: "draft_created".into(),
        at_unix_seconds: super::now()?,
        remote_id: Some(id),
        url: Some(Url::parse(url)?),
        linkedin: None,
    };
    event.validate()?;
    Ok(event)
}
pub(crate) fn deliver(
    project: &Project,
    source: &Source,
    confirm: &str,
    token_env: &str,
) -> Result<Event, Error> {
    let snapshot = super::load_source(project, source)?;
    if snapshot.channel != Channel::DevTo || snapshot.id()? != confirm {
        bail!("delivery requires a matching approved DEV review ID");
    }
    let history = super::store::load(project)?;
    let approved = super::require_approval(&history, confirm)?;
    if approved.approval.snapshot != snapshot {
        bail!("approved payload differs");
    }
    let mut transport = Curl::from_env(token_env)?;
    deliver_with(project, &snapshot, &mut transport)
}
pub(super) fn deliver_with(
    project: &Project,
    snapshot: &Snapshot,
    transport: &mut impl Transport,
) -> Result<Event, Error> {
    let id = approved_dev_id(snapshot)?;
    let mut db = crate::tasks::state::Store::open(project.root())?;
    if let Some(last) = prior_dev_delivery(&db, &id)? {
        return Ok(last);
    }
    owner(transport, snapshot)?;
    let started = Event {
        review: id.clone(),
        state: "started".into(),
        at_unix_seconds: super::now()?,
        remote_id: None,
        url: None,
        linkedin: None,
    };
    if let Some(existing) = db.begin_delivery(&started)? {
        return Ok(existing);
    }
    submit_draft(&mut db, snapshot, transport, started)
}

fn approved_dev_id(snapshot: &Snapshot) -> Result<String, Error> {
    snapshot.validate()?;
    if snapshot.channel != Channel::DevTo {
        bail!("only DEV draft delivery is implemented");
    }
    snapshot.id()
}

fn submit_draft(
    db: &mut crate::tasks::state::Store,
    snapshot: &Snapshot,
    transport: &mut impl Transport,
    started: Event,
) -> Result<Event, Error> {
    let response = transport.request("POST", "/api/articles", Some(&snapshot.text));
    let mut event = delivery_outcome(response, snapshot, started);
    event.at_unix_seconds = super::now()?;
    db.finish_delivery(&event)?;
    report_delivery_outcome(event)
}

fn prior_dev_delivery(db: &crate::tasks::state::Store, id: &str) -> Result<Option<Event>, Error> {
    if let Some(last) = db.delivery_events(Some(id))?.pop() {
        if matches!(last.state.as_str(), "draft_created" | "reconciled") {
            return Ok(Some(last));
        }
        if last.state != "rejected" {
            bail!("previous delivery is uncertain; reconcile it before retrying");
        }
    }
    Ok(None)
}

fn delivery_outcome(
    response: Result<Response, Error>,
    snapshot: &Snapshot,
    started: Event,
) -> Event {
    match response {
        Ok(response) if accepted_draft(&response, snapshot) => draft(
            snapshot,
            response.body["id"].as_u64().unwrap(),
            response.body["url"].as_str().unwrap(),
        )
        .unwrap_or(Event {
            state: "unknown".into(),
            ..started
        }),
        Ok(response)
            if (400..500).contains(&response.status) && !matches!(response.status, 408 | 409) =>
        {
            Event {
                state: "rejected".into(),
                ..started
            }
        }
        _ => Event {
            state: "unknown".into(),
            ..started
        },
    }
}

fn accepted_draft(response: &Response, snapshot: &Snapshot) -> bool {
    response.status == 201
        && response.body["id"].as_u64().is_some_and(|id| id > 0)
        && response.body.get("published_at") == Some(&Value::Null)
        && response.body["user"]["username"].as_str() == Some(snapshot.account.as_str())
        && response.body["url"].is_string()
}

fn report_delivery_outcome(event: Event) -> Result<Event, Error> {
    if event.state == "unknown" {
        bail!("DEV delivery outcome is unknown; inspect drafts and reconcile before retrying");
    }
    if event.state == "rejected" {
        bail!("DEV rejected this draft; review payload, credentials and platform limits");
    }
    Ok(event)
}
pub(crate) fn reconcile(
    project: &Project,
    review: &str,
    id: u64,
    token_env: &str,
) -> Result<Event, Error> {
    release::validate_id(review)?;
    let history = super::store::load(project)?;
    let snapshot = &super::require_approval(&history, review)?.approval.snapshot;
    if snapshot.channel != Channel::DevTo {
        bail!("only DEV draft reconciliation is implemented");
    }
    let mut transport = Curl::from_env(token_env)?;
    reconcile_with(project, snapshot, id, &mut transport)
}
pub(super) fn reconcile_with(
    project: &Project,
    snapshot: &Snapshot,
    id: u64,
    transport: &mut impl Transport,
) -> Result<Event, Error> {
    snapshot.validate()?;
    if snapshot.channel != Channel::DevTo || id == 0 {
        bail!("reconciliation requires an approved DEV draft");
    }
    let mut db = crate::tasks::state::Store::open(project.root())?;
    let last = last_approved_event(&db, snapshot)?;
    if matches!(last.state.as_str(), "draft_created" | "reconciled") && last.remote_id == Some(id) {
        return Ok(last);
    }
    if !matches!(last.state.as_str(), "started" | "unknown") {
        bail!("no uncertain DEV delivery to reconcile");
    }
    reconcile_draft(&mut db, snapshot, id, transport)
}

fn reconcile_draft(
    db: &mut crate::tasks::state::Store,
    snapshot: &Snapshot,
    id: u64,
    transport: &mut impl Transport,
) -> Result<Event, Error> {
    owner(transport, snapshot)?;
    let response = transport.request("GET", &format!("/api/articles/{id}"), None)?;
    verify_remote_draft(&response, snapshot, id)?;
    let body = &response.body;
    let mut event = draft(
        snapshot,
        id,
        body["url"]
            .as_str()
            .context("DEV draft response has no URL")?,
    )?;
    event.state = "reconciled".into();
    db.finish_delivery(&event)?;
    Ok(event)
}
fn last_approved_event(
    db: &crate::tasks::state::Store,
    snapshot: &Snapshot,
) -> Result<Event, Error> {
    let history = db.history()?;
    let id = snapshot.id()?;
    if super::require_approval(&history, &id)?.approval.snapshot != *snapshot {
        bail!("approved payload differs");
    }
    db.delivery_events(Some(&id))?
        .pop()
        .context("no DEV delivery intent to reconcile")
}

fn verify_remote_draft(response: &Response, snapshot: &Snapshot, id: u64) -> Result<(), Error> {
    let expected: Value = serde_json::from_str(&snapshot.text)?;
    let body = &response.body;
    if response.status != 200
        || body["id"].as_u64() != Some(id)
        || body["user"]["username"].as_str() != Some(snapshot.account.as_str())
        || body.get("published_at") != Some(&Value::Null)
        || !draft_contents_match(body, &expected)
    {
        bail!(
            "remote DEV draft does not match the approved author, content, canonical URL, cover image and tags"
        );
    }
    Ok(())
}

fn draft_contents_match(body: &Value, expected: &Value) -> bool {
    let article = &expected["article"];
    ["title", "body_markdown", "canonical_url"]
        .into_iter()
        .all(|field| body[field] == article[field])
        && body.get("cover_image") == Some(&article["main_image"])
        && remote_tags(body) == Some(expected_tags(expected))
        && article
            .get("description")
            .is_none_or(|description| body.get("description") == Some(description))
}

fn remote_tags(body: &Value) -> Option<Vec<String>> {
    let mut tags = body["tag_list"]
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    tags.sort();
    Some(tags)
}
fn expected_tags(body: &Value) -> Vec<String> {
    let mut tags = body["article"]["tags"]
        .as_str()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    tags.sort();
    tags
}
