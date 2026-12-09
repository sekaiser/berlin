//! CLI presentation of channel preparation, reviews and explicit draft delivery.
use crate::{
    args::announcement::{Action, DeliveryAction, LinkedInAction, Source},
    project::Project,
    tasks::announcement::{self, Review, ReviewState},
};
use anyhow::Error;
use std::path::{Path, PathBuf};

pub fn run(action: Action, files: Vec<PathBuf>) -> Result<(), Error> {
    let project = super::release::sealed_project(files)?;
    match action {
        Action::Preview { source } => {
            announcement::substack::preview(&project, &source).and_then(write_json)
        }
        Action::Delivery(action) => run_delivery(&project, action),
        Action::Deliveries { review } => show_deliveries(&project, review.as_deref()),
        Action::Prepare {
            release,
            document,
            output,
            updated,
        } => announcement::packages::prepare(&project, &release, &document, &output, updated)
            .and_then(write_json),
        Action::Review {
            source,
            approve,
            json,
        } => show_review(&project, &source, approve.as_deref(), json),
        Action::Record {
            source,
            url,
            confirm,
        } => record(&project, &source, &url, &confirm),
        Action::Status {
            directory,
            account,
            document,
            json,
        } => show_status(
            &project,
            directory.as_deref(),
            account.as_deref(),
            document.as_deref(),
            json,
        ),
    }
}

fn write_json(value: impl serde::Serialize) -> Result<(), Error> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

fn run_delivery(project: &Project, action: DeliveryAction) -> Result<(), Error> {
    match action {
        DeliveryAction::LinkedIn(action) => run_linkedin(project, action),
        DeliveryAction::Deliver {
            source,
            confirm,
            token_env,
        } => deliver(project, &source, &confirm, token_env.as_deref()),
        DeliveryAction::Reconcile {
            review,
            draft,
            token_env,
        } => announcement::delivery::reconcile(project, &review, draft, &token_env)
            .and_then(write_json),
    }
}

fn run_linkedin(project: &Project, action: LinkedInAction) -> Result<(), Error> {
    use announcement::linkedin::{self, connection};
    match action {
        LinkedInAction::Status { account } => {
            let member = connection::target(project, &account)?;
            write_json(
                serde_json::json!({"account":account,"member":member,"remote_checked":false}),
            )
        }
        LinkedInAction::Connect {
            account,
            token_env,
            confirm,
            version,
            organization,
        } => connection::connect(
            project,
            &account,
            &token_env,
            confirm.as_deref(),
            &version,
            organization.as_deref(),
        )
        .and_then(write_json),
        LinkedInAction::AuthStart {
            account,
            client_id,
            redirect,
            version,
            organization,
        } => connection::auth_start(
            project,
            &account,
            &client_id,
            &redirect,
            &version,
            organization.as_deref(),
        )
        .and_then(write_json),
        LinkedInAction::AuthFinish {
            account,
            callback,
            secret_env,
        } => {
            connection::auth_finish(project, &account, &callback, &secret_env).and_then(write_json)
        }
        LinkedInAction::Reconcile {
            review,
            post,
            reported,
            token_env,
        } => linkedin::reconcile(project, &review, &post, reported, token_env.as_deref())
            .and_then(write_json),
        LinkedInAction::CallbackPage { url, output } => {
            connection::callback_page(project, &url, &output).and_then(write_json)
        }
    }
}

fn show_deliveries(project: &Project, review: Option<&str>) -> Result<(), Error> {
    if let Some(id) = review {
        crate::tasks::release::validate_id(id)?;
    }
    write_json(crate::tasks::state::Store::open(project.root())?.delivery_events(review)?)
}

fn deliver(
    project: &Project,
    source: &Source,
    confirm: &str,
    token_env: Option<&str>,
) -> Result<(), Error> {
    if source.channel == "substack" {
        anyhow::bail!(
            "Substack delivery is manual: use 'announcement preview', publish in Substack, then 'announcement record'"
        );
    }
    let event = if source.channel == "linkedin" {
        announcement::linkedin::deliver(project, source, confirm, token_env)?
    } else {
        announcement::delivery::deliver(
            project,
            source,
            confirm,
            token_env.unwrap_or("DEVTO_API_KEY"),
        )?
    };
    write_json(event)
}

fn show_review(
    project: &Project,
    source: &Source,
    approve: Option<&str>,
    json: bool,
) -> Result<(), Error> {
    let review = announcement::review(project, source, approve)?;
    if json {
        write_json(review)
    } else {
        print_review(&review);
        Ok(())
    }
}

fn record(project: &Project, source: &Source, url: &str, confirm: &str) -> Result<(), Error> {
    let publication = announcement::record(project, source, url, confirm)?;
    write_json(publication)?;
    eprintln!(
        "Recorded your report only. Berlin did not publish, verify the remote text/account, or check that the website is live."
    );
    Ok(())
}

fn show_status(
    project: &Project,
    directory: Option<&Path>,
    account: Option<&str>,
    document: Option<&str>,
    json: bool,
) -> Result<(), Error> {
    let status = announcement::status(project, directory, account, document)?;
    if json {
        return write_json(status);
    }
    println!(
        "Announcement status — local records; remote delivery and website live status not verified"
    );
    for review in &status.reviews {
        print_review(review);
    }
    print_history(&status.history);
    if directory.is_none() {
        println!(
            "Pass a review directory and --account to compare current edited drafts with saved approvals."
        );
    }
    Ok(())
}

fn print_history(history: &[announcement::HistoryEntry]) {
    println!(
        "\n{} saved approvals (including any reported publications):",
        history.len()
    );
    for entry in history {
        let approval = &entry.approval;
        println!(
            "{} — {:?} / {}:{}",
            approval.review_id,
            approval.snapshot.document.id.0,
            approval.snapshot.channel(),
            approval.snapshot.account
        );
        match &entry.publication {
            Some(publication) => println!(
                "  {}: {}",
                publication.evidence_label(),
                publication.post_url
            ),
            None => println!("  Approved; no publication reported"),
        }
    }
}

fn print_review(review: &Review) {
    println!("\nReview: {}", review.review_id);
    println!(
        "Document: {:?} — {:?}",
        review.snapshot.document.id.0, review.snapshot.document.title
    );
    println!(
        "Account: {}:{}",
        review.snapshot.channel(),
        review.snapshot.account
    );
    println!("Article: {}", review.snapshot.article_url);
    println!(
        "Releases: {} -> {}",
        review.snapshot.before_release, review.snapshot.after_release
    );
    println!(
        "Content SHA-256: {}",
        review.snapshot.document.content_sha256
    );
    println!("Text SHA-256: {}", review.snapshot.text_sha256);
    print_channel_details(review);
    for warning in &review.snapshot.warnings {
        println!("Review note: {warning}");
    }
    println!(
        "Characters: {} / {} (Berlin default)",
        review.character_count, review.character_limit
    );
    println!(
        "State: {}",
        match review.state {
            ReviewState::ReviewRequired => "review required",
            ReviewState::Approved => "approved; no publication reported",
            ReviewState::ReportedPublished => "reported published; not remotely verified",
            ReviewState::SubmissionAccepted =>
                "LinkedIn accepted submission; live visibility not checked",
            ReviewState::ApiVerified => "LinkedIn content verified by API",
        }
    );
    if !review.approval_allowed {
        println!(
            "Approval unavailable: text is empty or exceeds Berlin's default character limit."
        );
    }
    if !review.same_revision_reports.is_empty() {
        println!(
            "Already reported for this document content/account: {}",
            review.same_revision_reports.join(", ")
        );
    }
    println!(
        "--- exact text begins ---\n{}\n--- exact text ends ---",
        review.snapshot.text
    );
    println!(
        "Approval covers these exact bytes, including whitespace. No live-state check or posting is performed."
    );
}

fn print_channel_details(review: &Review) {
    if let Some(image) = &review.snapshot.image {
        println!(
            "Teaser: {}\nAlternative text: {}\nImage SHA-256: {}",
            image.url, image.alt, image.sha256
        );
    }
    if let Some(target) = &review.snapshot.linkedin {
        if let Some(organization) = &target.organization {
            println!(
                "LinkedIn Page author: {} ({})",
                organization.name, organization.urn
            );
        }
        println!(
            "LinkedIn member: {} ({})\nVisibility: {}\nAPI version: {}",
            target.name, target.member_urn, target.visibility, target.api_version
        );
    }
    if review.snapshot.channel() == "substack" {
        let draft: announcement::substack::Draft =
            serde_json::from_str(&review.snapshot.text).expect("validated Substack edition");
        println!(
            "Substack publication: {}\nAudience: {:?}\nSend email: {} (manual setting)",
            draft
                .publication_url
                .as_ref()
                .map_or("not set", |url| url.as_str()),
            draft.audience,
            draft.send_email
        );
    }
}
