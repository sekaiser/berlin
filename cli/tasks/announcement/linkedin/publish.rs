use super::super::{HistoryEntry, delivery::Event};
use super::{
    connection,
    http::{self, Curl, Request, Response, Transport},
    *,
};
use crate::tasks::state::Store;
use serde_json::{Value, json};

fn api(
    transport: &mut impl Transport,
    token: &str,
    target: &Target,
    method: &'static str,
    path: &str,
    body: Option<&Value>,
) -> Result<Response, Error> {
    let bytes = body.map(serde_json::to_vec).transpose()?;
    transport.send(Request {
        method,
        url: http::endpoint(path)?,
        bearer: Some(token),
        content_type: "application/json",
        version: Some(&target.api_version),
        body: bytes.as_deref(),
    })
}
pub(super) fn little(text: &str) -> String {
    let mut output = String::new();
    for c in text.chars() {
        if "|{}@[]()<>#\\*_~".contains(c) {
            output.push('\\');
        }
        output.push(c);
    }
    output
}
pub(super) fn payload(snapshot: &Snapshot, image: Option<&str>) -> Result<Value, Error> {
    let target = snapshot
        .linkedin
        .as_ref()
        .context("LinkedIn author is not bound; connect and review again")?;
    if snapshot.channel != Channel::LinkedIn
        || !snapshot.text.contains(snapshot.article_url.as_str())
    {
        bail!("a LinkedIn announcement must include its sealed article URL");
    }
    let mut value = json!({"author":target.author_urn(),"commentary":little(&snapshot.text),
        "visibility":target.visibility,"distribution":{"feedDistribution":"MAIN_FEED","targetEntities":[],"thirdPartyDistributionChannels":[]},
        "lifecycleState":"PUBLISHED","isReshareDisabledByAuthor":false});
    match (&snapshot.image, image) {
        (Some(preview), Some(id)) => {
            super::urn(id, "urn:li:image:")?;
            value["content"] =
                json!({"media":{"id":id,"title":snapshot.document.title,"altText":preview.alt}});
        }
        (None, None) => {}
        _ => bail!("LinkedIn teaser differs from the approval"),
    }
    Ok(value)
}
pub(super) fn image_bytes(
    project: &Project,
    source: &Source,
    snapshot: &Snapshot,
) -> Result<Option<Vec<u8>>, Error> {
    let Some(image) = &snapshot.image else {
        return Ok(None);
    };
    let filename = image.filename()?;
    if !["png", "jpg", "jpeg", "gif"]
        .iter()
        .any(|ext| filename.to_ascii_lowercase().ends_with(&format!(".{ext}")))
    {
        bail!("LinkedIn image delivery requires a PNG, JPEG or GIF teaser");
    }
    let root = project.root().join(&source.directory);
    let path = root.join(&filename);
    release::ensure_file(&path)?;
    let file = release::ReleaseFile {
        path: filename,
        bytes: std::fs::metadata(path)?.len(),
        sha256: image.sha256.clone(),
    };
    Ok(Some(release::read_verified_file(
        &root,
        &file,
        10 * 1024 * 1024,
    )?))
}
fn prepare_image(
    transport: &mut impl Transport,
    token: &str,
    target: &Target,
    bytes: Option<&[u8]>,
) -> Result<Option<String>, Error> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let response = api(
        transport,
        token,
        target,
        "POST",
        "/rest/images?action=initializeUpload",
        Some(&json!({"initializeUploadRequest":{"owner":target.author_urn()}})),
    )?;
    if response.status != 200 {
        bail!("LinkedIn refused image initialization");
    }
    let upload = ImageUpload::parse(&response.body["value"])?;
    let response = transport.send(Request {
        method: "PUT",
        url: upload.url,
        bearer: Some(token),
        content_type: "application/octet-stream",
        version: None,
        body: Some(bytes),
    })?;
    if !matches!(response.status, 200 | 201) {
        bail!("LinkedIn did not accept the image upload");
    }
    Ok(Some(upload.urn))
}
struct ImageUpload {
    urn: String,
    url: Url,
}

impl ImageUpload {
    fn parse(value: &Value) -> Result<Self, Error> {
        let urn = value["image"]
            .as_str()
            .context("LinkedIn returned no image URN")?
            .to_owned();
        super::urn(&urn, "urn:li:image:")?;
        let url = Url::parse(
            value["uploadUrl"]
                .as_str()
                .context("LinkedIn returned no image upload URL")?,
        )?;
        if !http::allowed_url(&url)
            || url.host_str() != Some("www.linkedin.com")
            || !url.path().starts_with("/dms-uploads/")
        {
            bail!("refusing an unexpected LinkedIn image upload destination");
        }
        if value["uploadUrlExpiresAt"]
            .as_u64()
            .is_some_and(|t| super::super::now().is_ok_and(|now| t / 1000 <= now))
        {
            bail!("LinkedIn image upload URL has expired");
        }
        Ok(Self { urn, url })
    }
}

pub(crate) fn deliver(
    project: &Project,
    source: &Source,
    confirm: &str,
    token_env: Option<&str>,
) -> Result<Event, Error> {
    let _lock = super::super::store::lock(project)?;
    let (snapshot, history) = load_approved_snapshot(project, source, confirm)?;
    if let Some(last) = prepare_delivery(project, &source.account, &snapshot, &history, confirm)? {
        return Ok(last);
    }
    let token = connection::credential(project, &source.account, token_env)?;
    let image = image_bytes(project, source, &snapshot)?;
    deliver_with(project, &snapshot, &token, image.as_deref(), &mut Curl)
}

fn prepare_delivery(
    project: &Project,
    account: &str,
    snapshot: &Snapshot,
    history: &[HistoryEntry],
    confirm: &str,
) -> Result<Option<Event>, Error> {
    ensure_connection(project, account, snapshot)?;
    let db = Store::open(project.root())?;
    if let Some(last) = previous_delivery(
        &db,
        confirm,
        "previous LinkedIn delivery is uncertain; reconcile before retrying",
    )? {
        return Ok(Some(last));
    }
    guard_related_deliveries(&db, history, snapshot, confirm)?;
    drop(db);
    Ok(None)
}

fn load_approved_snapshot(
    project: &Project,
    source: &Source,
    confirm: &str,
) -> Result<(Snapshot, Vec<HistoryEntry>), Error> {
    let snapshot = super::super::load_source(project, source)?;
    if snapshot.id()? != confirm || snapshot.channel != Channel::LinkedIn {
        bail!("delivery requires the approved LinkedIn review ID");
    }
    let history = super::super::store::load(project)?;
    require_snapshot(&history, confirm, &snapshot)?;
    Ok((snapshot, history))
}

fn require_snapshot(
    history: &[HistoryEntry],
    review: &str,
    snapshot: &Snapshot,
) -> Result<(), Error> {
    if super::super::require_approval(history, review)?
        .approval
        .snapshot
        != *snapshot
    {
        bail!("approved LinkedIn payload differs");
    }
    Ok(())
}

fn ensure_connection(project: &Project, account: &str, snapshot: &Snapshot) -> Result<(), Error> {
    let target = snapshot
        .linkedin
        .as_ref()
        .context("LinkedIn is not connected; authorize and review again")?;
    if connection::target(project, account)?.as_ref() != Some(target) {
        bail!("LinkedIn connection changed; review again");
    }
    Ok(())
}

fn previous_delivery(
    db: &Store,
    review: &str,
    uncertain: &'static str,
) -> Result<Option<Event>, Error> {
    let Some(last) = db.delivery_events(Some(review))?.pop() else {
        return Ok(None);
    };
    if last.settled() {
        return Ok(Some(last));
    }
    if last.state != "rejected" {
        bail!("{uncertain}");
    }
    Ok(None)
}

fn guard_related_deliveries(
    db: &Store,
    history: &[HistoryEntry],
    snapshot: &Snapshot,
    confirm: &str,
) -> Result<(), Error> {
    for entry in history
        .iter()
        .filter(|e| e.approval.snapshot.same_revision(snapshot) && e.approval.review_id != confirm)
    {
        if entry.publication.is_some()
            || db
                .delivery_events(Some(&entry.approval.review_id))?
                .last()
                .is_some_and(|e| e.state != "rejected")
        {
            bail!(
                "this revision/account already has a reported or unresolved delivery: {}",
                entry.approval.review_id
            );
        }
    }
    Ok(())
}

pub(super) fn deliver_with(
    project: &Project,
    snapshot: &Snapshot,
    token: &str,
    bytes: Option<&[u8]>,
    transport: &mut impl Transport,
) -> Result<Event, Error> {
    ApprovedSubmission::load(project, snapshot)?.deliver(token, bytes, transport)
}

struct ApprovedSubmission<'a> {
    db: Store,
    id: String,
    snapshot: &'a Snapshot,
    target: &'a Target,
}

impl<'a> ApprovedSubmission<'a> {
    fn load(project: &Project, snapshot: &'a Snapshot) -> Result<Self, Error> {
        snapshot.validate()?;
        payload(
            snapshot,
            snapshot.image.as_ref().map(|_| "urn:li:image:preflight"),
        )?;
        let target = snapshot
            .linkedin
            .as_ref()
            .context("missing LinkedIn target")?;
        let id = snapshot.id()?;
        let db = Store::open(project.root())?;
        let history = db.history()?;
        require_snapshot(&history, &id, snapshot)?;
        Ok(Self {
            db,
            id,
            snapshot,
            target,
        })
    }

    fn deliver(
        mut self,
        token: &str,
        bytes: Option<&[u8]>,
        transport: &mut impl Transport,
    ) -> Result<Event, Error> {
        if let Some(last) = previous_delivery(
            &self.db,
            &self.id,
            "previous delivery is uncertain; reconcile before retrying",
        )? {
            return Ok(last);
        }
        validate_delivery_input(transport, token, self.target, self.snapshot, bytes)?;
        let event = started_event(self.id, self.target)?;
        if let Some(old) = self.db.begin_delivery(&event)? {
            return Ok(old);
        }
        submit_post(&mut self.db, event, self.snapshot, token, bytes, transport)
    }
}

fn validate_delivery_input(
    transport: &mut impl Transport,
    token: &str,
    target: &Target,
    snapshot: &Snapshot,
    bytes: Option<&[u8]>,
) -> Result<(), Error> {
    connection::verify_target(
        transport,
        token,
        target,
        super::organization::Permission::Create,
    )?;
    check_approved_image(snapshot, bytes)
}

fn check_approved_image(snapshot: &Snapshot, bytes: Option<&[u8]>) -> Result<(), Error> {
    if snapshot.image.is_some() != bytes.is_some()
        || bytes.is_some_and(|b| release::digest(b) != snapshot.image.as_ref().unwrap().sha256)
    {
        bail!("LinkedIn image bytes differ from the approval");
    }
    Ok(())
}

fn started_event(id: String, target: &Target) -> Result<Event, Error> {
    Ok(Event {
        review: id,
        state: "started".into(),
        at_unix_seconds: super::super::now()?,
        remote_id: None,
        url: None,
        linkedin: Some(Attempt {
            target: target.clone(),
            image_urn: None,
            post_urn: None,
        }),
    })
}

fn submit_post(
    db: &mut Store,
    mut event: Event,
    snapshot: &Snapshot,
    token: &str,
    image_bytes: Option<&[u8]>,
    transport: &mut impl Transport,
) -> Result<Event, Error> {
    let target = snapshot
        .linkedin
        .as_ref()
        .expect("preflight LinkedIn target");
    let body = prepare_submission(db, &mut event, snapshot, token, image_bytes, transport)?;
    let response = api(transport, token, target, "POST", "/rest/posts", Some(&body));
    let outcome = PostOutcome::from_response(response);
    outcome.apply(&mut event);
    event.at_unix_seconds = super::super::now()?;
    db.finish_delivery(&event)?;
    report_post_result(event)
}

fn prepare_submission(
    db: &mut Store,
    event: &mut Event,
    snapshot: &Snapshot,
    token: &str,
    bytes: Option<&[u8]>,
    transport: &mut impl Transport,
) -> Result<Value, Error> {
    let target = snapshot
        .linkedin
        .as_ref()
        .expect("preflight LinkedIn target");
    let image = match prepare_image(transport, token, target, bytes) {
        Ok(image) => image,
        Err(_) => {
            event.state = "rejected".into();
            event.at_unix_seconds = super::super::now()?;
            db.finish_delivery(event)?;
            bail!("LinkedIn media preparation failed; no post was submitted");
        }
    };
    let body = payload(snapshot, image.as_deref())?;
    event.state = "submitting".into();
    event.at_unix_seconds = super::super::now()?;
    event.linkedin.as_mut().unwrap().image_urn = image;
    db.finish_delivery(event)?; // Durable boundary before the non-idempotent POST.
    Ok(body)
}

enum PostOutcome {
    Submitted { post: String, url: Url },
    Rejected,
    Unknown,
}

impl PostOutcome {
    fn from_response(response: Result<Response, Error>) -> Self {
        match response {
            Ok(response) if response.status == 201 => {
                let post = response.headers.get("x-restli-id");
                match post.and_then(|id| super::post_url(id).ok().map(|url| (id, url))) {
                    Some((id, url)) => Self::Submitted {
                        post: id.clone(),
                        url,
                    },
                    None => Self::Unknown,
                }
            }
            Ok(response)
                if (400..500).contains(&response.status)
                    && !matches!(response.status, 408 | 409) =>
            {
                Self::Rejected
            }
            _ => Self::Unknown,
        }
    }

    fn apply(self, event: &mut Event) {
        let state = match self {
            Self::Submitted { post, url } => {
                event
                    .linkedin
                    .as_mut()
                    .expect("LinkedIn pending delivery")
                    .post_urn = Some(post);
                event.url = Some(url);
                "submitted"
            }
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
        };
        event.state = state.into();
    }
}

fn report_post_result(event: Event) -> Result<Event, Error> {
    match event.state.as_str() {
        "submitted" => Ok(event),
        "rejected" => bail!(
            "LinkedIn rejected the post; check permissions, limits and API version before retrying"
        ),
        _ => bail!(
            "LinkedIn submission outcome is unknown; inspect your profile and reconcile before retrying"
        ),
    }
}

pub(crate) fn reconcile(
    project: &Project,
    review: &str,
    post: &str,
    reported: bool,
    token_env: Option<&str>,
) -> Result<Event, Error> {
    let _lock = super::super::store::lock(project)?;
    let history = super::super::store::load(project)?;
    let snapshot = &super::super::require_approval(&history, review)?
        .approval
        .snapshot;
    reconcile_approved(project, review, snapshot, post, reported, token_env)
}

fn reconcile_approved(
    project: &Project,
    review: &str,
    snapshot: &Snapshot,
    post: &str,
    reported: bool,
    token_env: Option<&str>,
) -> Result<Event, Error> {
    let mut db = Store::open(project.root())?;
    let event = match reconciliation(&db, review, post)? {
        Reconciliation::Recorded(event) => return Ok(event),
        Reconciliation::Pending(event) => event,
    };
    reconcile_pending(project, &mut db, snapshot, event, post, reported, token_env)
}

fn reconcile_pending(
    project: &Project,
    db: &mut Store,
    snapshot: &Snapshot,
    event: Event,
    post: &str,
    reported: bool,
    token_env: Option<&str>,
) -> Result<Event, Error> {
    snapshot
        .linkedin
        .as_ref()
        .context("missing LinkedIn target")?;
    let url = super::post_url(post)?;
    if !reported {
        let token = connection::credential(project, &snapshot.account, token_env)?;
        verify_remote(snapshot, &event, &token, post, &mut Curl)?;
    }
    finish_reconciliation(db, event, snapshot, post, url, reported)
}

enum Reconciliation {
    Recorded(Event),
    Pending(Event),
}

fn reconciliation(db: &Store, review: &str, post: &str) -> Result<Reconciliation, Error> {
    let event = db
        .delivery_events(Some(review))?
        .pop()
        .context("no LinkedIn submission to reconcile")?;
    if event.linkedin.is_none() {
        bail!("this is not a LinkedIn delivery");
    }
    if event.settled() && event.linkedin.as_ref().unwrap().post_urn.as_deref() == Some(post) {
        return Ok(Reconciliation::Recorded(event));
    }
    if !matches!(event.state.as_str(), "unknown" | "submitting") {
        bail!("no uncertain LinkedIn submission to reconcile");
    }
    Ok(Reconciliation::Pending(event))
}

fn finish_reconciliation(
    db: &mut Store,
    mut event: Event,
    snapshot: &Snapshot,
    post: &str,
    url: Url,
    reported: bool,
) -> Result<Event, Error> {
    event.matches_snapshot(snapshot)?;
    event.state = if reported { "reported" } else { "reconciled" }.into();
    event.at_unix_seconds = super::super::now()?;
    event.url = Some(url);
    event.linkedin.as_mut().unwrap().post_urn = Some(post.into());
    db.finish_delivery(&event)?;
    Ok(event)
}

pub(super) fn verify_remote(
    snapshot: &Snapshot,
    event: &Event,
    token: &str,
    post: &str,
    transport: &mut impl Transport,
) -> Result<(), Error> {
    super::post_url(post)?;
    let attempt = event
        .linkedin
        .as_ref()
        .context("missing LinkedIn delivery")?;
    connection::verify_target(
        transport,
        token,
        &attempt.target,
        super::organization::Permission::View,
    )?;
    let response = read_post(transport, token, &attempt.target, post)?;
    let expected = payload(snapshot, attempt.image_urn.as_deref())?;
    verify_post_fields(&response.body, &expected, post)?;
    if snapshot.image.is_some() {
        verify_post_media(&response.body, &expected)
    } else if response.body["content"].is_null() {
        Ok(())
    } else {
        bail!("unexpected LinkedIn media");
    }
}

fn read_post(
    transport: &mut impl Transport,
    token: &str,
    target: &Target,
    post: &str,
) -> Result<Response, Error> {
    let encoded = percent_encoding::utf8_percent_encode(post, percent_encoding::NON_ALPHANUMERIC);
    let response = api(
        transport,
        token,
        target,
        "GET",
        &format!("/rest/posts/{encoded}?viewContext=AUTHOR"),
        None,
    )?;
    if response.status != 200 {
        bail!(
            "LinkedIn read-back unavailable; members require restricted r_member_social and Pages require r_organization_social. Inspect the post and use --reported only after checking it yourself"
        );
    }
    Ok(response)
}

fn verify_post_fields(body: &Value, expected: &Value, post: &str) -> Result<(), Error> {
    for field in ["author", "commentary", "visibility"] {
        if body[field] != expected[field] {
            bail!("LinkedIn post differs from the approved content/member");
        }
    }
    if body["id"] != post
        || body["lifecycleState"] != "PUBLISHED"
        || body["distribution"]["feedDistribution"] != "MAIN_FEED"
    {
        bail!("LinkedIn post has not reached the approved published state");
    }
    Ok(())
}

fn verify_post_media(body: &Value, expected: &Value) -> Result<(), Error> {
    for field in ["id", "altText", "title"] {
        if body["content"]["media"][field] != expected["content"]["media"][field] {
            bail!("LinkedIn post media differs from the approved upload");
        }
    }
    Ok(())
}
