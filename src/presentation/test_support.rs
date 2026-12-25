use crate::domain::{catalog::ProviderId, library::Track};

pub(crate) fn track_from(provider: ProviderId, id: &str) -> Track {
    Track::from_provider(
        provider,
        id.into(),
        format!("https://example.com/{id}"),
        format!("Track {id}"),
        "Artist",
        10,
        String::new(),
        None,
        None,
    )
}

pub(crate) fn track(id: &str) -> Track {
    track_from(ProviderId::YouTube, id)
}
