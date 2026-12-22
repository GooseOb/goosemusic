use crate::{
    domain::{catalog::ProviderId, library::Track},
    infrastructure::lyrics::{LyricLine, Lyrics, LyricsProvider},
    presentation::{
        model::{pane::PaneId, LyricsData, LyricsViewMode, ViewKind},
        update::MusicPlayer,
    },
};

pub(crate) fn track(id: &str) -> Track {
    Track::from_provider(
        ProviderId::YouTube,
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

pub(crate) fn open_lyrics(player: &mut MusicPlayer, pane: PaneId, mode: LyricsViewMode) {
    player.view_data_in_mut(pane).kind = ViewKind::Lyrics(LyricsData {
        mode,
        ..Default::default()
    });
}

fn plain_lyrics(lines: &[&str]) -> Lyrics {
    Lyrics {
        lines: lines
            .iter()
            .map(|text| LyricLine {
                time: None,
                text: (*text).into(),
                description: String::new(),
            })
            .collect(),
        plain: lines.join("\n"),
        provider: LyricsProvider::LyricsOvh,
        translations: Vec::new(),
    }
}

fn timed_lyrics(times: &[f32], texts: &[&str]) -> Lyrics {
    Lyrics {
        lines: times
            .iter()
            .zip(texts)
            .map(|(time, text)| LyricLine {
                time: Some(*time),
                text: (*text).into(),
                description: String::new(),
            })
            .collect(),
        plain: String::new(),
        provider: LyricsProvider::LrcLib,
        translations: Vec::new(),
    }
}

pub(crate) fn set_plain(player: &mut MusicPlayer, pane: PaneId, lines: &[&str]) {
    player
        .lyrics_in_mut(pane)
        .unwrap()
        .apply_lyrics("id", plain_lyrics(lines), None, Vec::new());
}

pub(crate) fn set_timed(player: &mut MusicPlayer, pane: PaneId, times: &[f32], texts: &[&str]) {
    player.lyrics_in_mut(pane).unwrap().apply_lyrics(
        "id",
        timed_lyrics(times, texts),
        None,
        Vec::new(),
    );
}
