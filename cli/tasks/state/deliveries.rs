//! Durable remote-attempt boundaries. A crash after start always requires reconciliation.
use super::*;
use crate::tasks::announcement::delivery::Event;

pub(super) fn schema(tx: &rusqlite::Transaction<'_>) -> Result<(), Error> {
    tx.execute_batch("CREATE TABLE delivery_events(sequence INTEGER PRIMARY KEY, review_id TEXT NOT NULL REFERENCES approvals(id), payload TEXT NOT NULL, digest TEXT NOT NULL); CREATE INDEX delivery_review ON delivery_events(review_id,sequence);")?;
    Ok(())
}
impl Store {
    pub(crate) fn delivery_events(&self, review: Option<&str>) -> Result<Vec<Event>, Error> {
        let mut query=self.connection.prepare("SELECT review_id,payload,digest FROM delivery_events WHERE (?1 IS NULL OR review_id=?1) ORDER BY sequence")?;
        let mut rows = query.query([review])?;
        let mut out = vec![];
        while let Some(row) = rows.next()? {
            out.push(decode_event_row(row)?);
        }
        Ok(out)
    }
    pub(crate) fn begin_delivery(&mut self, event: &Event) -> Result<Option<Event>, Error> {
        validate_intent(event)?;
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        read_delivery_approval(&tx, event)?;
        if let Some(settled) = settled_or_retryable(last_event_row(&tx, &event.review).optional()?)?
        {
            return Ok(Some(settled));
        }
        append_event(&tx, event)?;
        tx.commit()?;
        Ok(None)
    }
    pub(crate) fn finish_delivery(&mut self, event: &Event) -> Result<(), Error> {
        event.validate()?;
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        validate_resolution(&tx, event)?;
        let approval = read_delivery_approval(&tx, event)?;
        if let Some(publication) = event.publication() {
            check_unique_publication(&tx, &event.review, &approval, &publication)?;
            record_publication(&tx, &event.review, &publication)?;
        }
        append_event(&tx, event)?;
        tx.commit()?;
        Ok(())
    }
    pub(super) fn validate_deliveries(&self) -> Result<(), Error> {
        let mut last = BTreeMap::<String, Event>::new();
        let approvals = self.records::<announcement::Approval>("approvals")?;
        for event in self.delivery_events(None)? {
            validate_historical_event(
                &event,
                last.get(&event.review),
                approvals.get(&event.review),
            )?;
            last.insert(event.review.clone(), event);
        }
        for (id, report) in self.records::<announcement::Publication>("reports")? {
            validate_publication_receipt(&report, last.get(&id))?;
        }
        Ok(())
    }
}

fn last_event_row(connection: &Connection, review: &str) -> rusqlite::Result<(String, String)> {
    connection.query_row(
        "SELECT payload,digest FROM delivery_events WHERE review_id=?1 ORDER BY sequence DESC LIMIT 1",
        [review],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

fn validate_intent(event: &Event) -> Result<(), Error> {
    event.validate()?;
    if event.state != "started" {
        bail!("delivery must start with an intent");
    }
    Ok(())
}

fn decode_event(payload: &str, digest: &str) -> Result<Event, Error> {
    verify(payload, digest)?;
    let event: Event = serde_json::from_str(payload)?;
    event.validate()?;
    Ok(event)
}

fn decode_event_row(row: &rusqlite::Row<'_>) -> Result<Event, Error> {
    let id: String = row.get(0)?;
    let payload: String = row.get(1)?;
    let digest: String = row.get(2)?;
    let event = decode_event(&payload, &digest)?;
    if event.review != id {
        bail!("delivery event identity mismatch");
    }
    Ok(event)
}

fn read_delivery_approval(
    connection: &Connection,
    event: &Event,
) -> Result<announcement::Approval, Error> {
    let (payload, digest): (String, String) = connection.query_row(
        "SELECT payload,digest FROM approvals WHERE id=?1",
        [&event.review],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let approval = decode_approval(&payload, &digest)?;
    event.matches_snapshot(&approval.snapshot)?;
    Ok(approval)
}

fn decode_approval(payload: &str, digest: &str) -> Result<announcement::Approval, Error> {
    verify_bounded(payload, digest, announcement::MAX_APPROVAL_BYTES)?;
    Ok(serde_json::from_str(payload)?)
}

fn settled_or_retryable(previous: Option<(String, String)>) -> Result<Option<Event>, Error> {
    let Some((payload, digest)) = previous else {
        return Ok(None);
    };
    let old = decode_event(&payload, &digest)?;
    if old.settled() {
        return Ok(Some(old));
    }
    if old.state != "rejected" {
        bail!("previous delivery is uncertain; reconcile it before retrying");
    }
    Ok(None)
}

fn validate_resolution(connection: &Connection, event: &Event) -> Result<(), Error> {
    let (payload, digest) =
        last_event_row(connection, &event.review).context("no delivery intent to resolve")?;
    let previous = decode_event(&payload, &digest)?;
    if !matches!(
        previous.state.as_str(),
        "started" | "submitting" | "unknown"
    ) {
        bail!("delivery already settled");
    }
    if !event.follows(Some(&previous)) {
        bail!("invalid delivery transition");
    }
    Ok(())
}

fn check_unique_publication(
    connection: &Connection,
    review: &str,
    approval: &announcement::Approval,
    publication: &announcement::Publication,
) -> Result<(), Error> {
    let mut statement = connection.prepare("SELECT r.payload,r.digest,a.payload,a.digest FROM reports r JOIN approvals a ON a.id=r.id WHERE r.id<>?1")?;
    let rows = statement.query_map([review], |row| {
        Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
    })?;
    for row in rows {
        check_other_publication(row?, approval, publication)?;
    }
    Ok(())
}

fn check_other_publication(
    [report, digest, context, context_digest]: [String; 4],
    approval: &announcement::Approval,
    publication: &announcement::Publication,
) -> Result<(), Error> {
    verify(&report, &digest)?;
    verify_bounded(&context, &context_digest, announcement::MAX_APPROVAL_BYTES)?;
    let old: announcement::Publication = serde_json::from_str(&report)?;
    let old_approval: announcement::Approval = serde_json::from_str(&context)?;
    if old.post_url == publication.post_url
        || old_approval.snapshot.same_revision(&approval.snapshot)
    {
        bail!("this post URL or article revision is already recorded under another review");
    }
    Ok(())
}

fn record_publication(
    connection: &Connection,
    review: &str,
    publication: &announcement::Publication,
) -> Result<(), Error> {
    let prior: Option<(String, String)> = connection
        .query_row(
            "SELECT payload,digest FROM reports WHERE id=?1",
            [review],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((old, digest)) = prior {
        return validate_prior_publication(&old, &digest, publication);
    }
    let payload = encode(publication)?;
    connection.execute(
        "INSERT INTO reports VALUES (?1,?2,?3)",
        params![review, payload, release::digest(payload.as_bytes())],
    )?;
    Ok(())
}

fn validate_prior_publication(
    payload: &str,
    digest: &str,
    publication: &announcement::Publication,
) -> Result<(), Error> {
    verify(payload, digest)?;
    let prior: announcement::Publication = serde_json::from_str(payload)?;
    if prior.post_url != publication.post_url {
        bail!("publication URL already recorded differently");
    }
    Ok(())
}

fn append_event(connection: &Connection, event: &Event) -> Result<(), Error> {
    let payload = encode(event)?;
    connection.execute(
        "INSERT INTO delivery_events(review_id,payload,digest) VALUES (?1,?2,?3)",
        params![event.review, payload, release::digest(payload.as_bytes())],
    )?;
    Ok(())
}

fn validate_historical_event(
    event: &Event,
    previous: Option<&Event>,
    approval: Option<&announcement::Approval>,
) -> Result<(), Error> {
    if !event.follows(previous) {
        bail!("invalid delivery event sequence");
    }
    event.matches_snapshot(&approval.context("missing delivery approval")?.snapshot)
}

fn validate_publication_receipt(
    report: &announcement::Publication,
    event: Option<&Event>,
) -> Result<(), Error> {
    if report.requires_api_receipt() && event.is_none_or(|e| !report.api_receipt_matches(e)) {
        bail!("API publication record has no matching delivery receipt");
    }
    Ok(())
}
