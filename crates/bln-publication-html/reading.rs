use berlin_document::{Block, Document, plain_text};
use berlin_publication::{Result, walk_blocks};

const WORDS_PER_MINUTE: usize = 220;

/// Estimate from the parsed document, so summaries and code listings do not
/// determine the duration. Media runtimes require their own authored metadata.
pub(crate) fn reading_minutes(doc: &Document, kind: &str) -> Result<Option<usize>> {
    let kind = kind.strip_prefix("custom:").unwrap_or(kind);
    if matches!(kind, "video" | "presentation") {
        return Ok(None);
    }

    let mut words = 0;
    walk_blocks(&doc.blocks, &mut |block| {
        if !matches!(block, Block::Code(_)) {
            words += block
                .inline_passages()
                .map(|passage| word_count(&plain_text(passage)))
                .sum::<usize>();
        }
        Ok(())
    })?;
    Ok((words > 0).then(|| words.div_ceil(WORDS_PER_MINUTE)))
}

fn word_count(text: &str) -> usize {
    text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’' | '-'))
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_boundaries_keep_contractions_compounds_and_unicode() {
        assert_eq!(word_count("Café’s time-series, naïve. -- 220"), 4);
    }
}
