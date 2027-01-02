# Lyrics

Read this when adding a lyrics provider, changing the lyrics pane, or touching
the AI-translate flow.

## Providers

`infrastructure/lyrics/mod.rs` defines `LyricsProvider` (`LrcLib` default, `LrcMux`, `LyricsOvh`,
`Genius`, `NetEase`, plus `Custom` as the tag for user-authored entries) and the
`Lyrics`/`LyricLine` types. `lrc.rs` parses timestamps, `matcher.rs` scores
title/artist candidates, and `get_json_opt`/`get_text_opt` in
`infrastructure/support/net.rs` wrap the shared agents with a `404`-as-no-record
JSON/text GET. Fetchers are one file each:

- `lrclib.rs` — LRCLib and LrcMux.
- `netease.rs` — NetEase Cloud Music for CJK catalogs: form-POST search and lyric
  endpoints, Chinese translation and romanization delivered as loaded
  translations.
- `lyrics_ovh.rs`, `genius.rs` — Genius is a keyless web API: lyrics come from the
  embedded `__PRELOADED_STATE__`, with a container-scrape fallback; per-line
  annotations and the song blurb become notes. `translation_songs` is fetched
  lazily behind a language picker row.

`Custom` is deliberately absent from `LyricsProvider::all()`: it tags user-added
lyrics rather than a fetchable service, and named entries render as their own tabs
from `LyricsState::custom_names`. Named per-track lyrics (plain or LRC-synced) are
editable and deletable from the lyrics view and appear after the provider tabs.

## View and history

Lyrics is a normal `ViewKind::Lyrics` history entry, one per pane: the playbar
button (or the Open Lyrics shortcut) pushes it, and pressing it again navigates
back. Its `LyricsData` persists the chosen provider, display mode and selected
custom entry; loaded lyrics, editors, translation selection and scroll viewport
are `#[serde(skip)]` runtime state inside the entry, rebuilt empty on restore. A
restored custom entry is reopened from the lyrics cache when it still exists for
the current track, and dropped otherwise. Custom entries can be edited and
deleted from this view.

In plain and synced modes the highlighted row is the active lyric: the picked
plain row, or the line synced to playback. Each lyric row is a hover target,
separate from the active line: the mouse hovering it or Up/Down/J-K stepping
it moves that cursor and scrolls it into view, Home/End jump to the ends, and
Enter or a click makes the hovered line active (plain: pick/unpick; synced: seek
to its timestamp). Ctrl+C copies the active line while a lyric row is hovered; over
the queue the same shortcut copies the queue selection instead. Right-click
copies the whole view. Selectable mode keeps its editor's own copy binding;
none of these paths touch PRIMARY. Keyboard navigation parks the hover on the
last line hovered in that pane (or the active line on a first visit) and the
list-focus toggle moves it between the pane and the queue. Keys follow a lyric
hover only in the focused pane, and a hover left pointing past the end of
changed lyrics is re-parked on a live row. The active line is read from the
rendered rows, so plain-only lyrics without timed lines still copy the picked
one. The hover highlight comes only from the tracked hover (not the button's
own hover status), so the cursor sitting on a row never paints it while the
keyboard owns the hover.

In-lyrics search shares the track list's `ListSearch` state, `ListSearchTarget`,
match bar (`view_list_search`) and fuzzy match stepping: `Ctrl+F` in a
lyrics pane (or the corner search button) opens a bar that highlights every
matching line with n/total, moves the lyric hover between matches with
Up/Down or N/P, and scrolls each current match into view; Escape closes it.
Switching to `Selectable` mode, entering lyrics editing (including from a
finished AI translation), or any view change of the pane closes the search.
Displayed-line changes reconcile the matches through `reconcile_lyrics_search`
via `revalidate_lyrics_view`, refreshing the current match without claiming
keyboard hover or scrolling as a side effect.

## Cache and requests

`infrastructure/data/lyrics_cache.rs` persists fetched and user-authored lyrics keyed by track.
Fetched track keys are capped by the configurable Settings limit (default 2,000):
inserting refreshes recency, the oldest keys are evicted when over the cap, and
lowering the limit trims immediately and is persisted. A legacy cache without
insertion order rebuilds it on load before trimming. User-authored custom entries
are never counted or evicted. The view paints the cache immediately and fetches in
the background; one in-flight request per track+provider serves every waiting pane
(`lyrics_requests`), and the tick is only a safety net. `LyricsFetched` and
`LyricsTranslationFetched` carry the provider so the reply lands in the right tab.

The floating refresh button re-fetches the selected network provider without
consulting the cache; custom entries show the edit button instead.

## Config

`config.json`: `default_lyrics_provider` (provider a newly opened lyrics pane
starts with), `disabled_lyrics_providers` (switched-off providers) and
`max_lyrics_cache_entries` (fetched lyrics cache cap). All are edited in Settings;
the cache-cap field shows the current cached entry count. Switching a provider off
removes it from the picker and reconciles the default and any open lyrics pane to
an enabled one (`Config::enabled_lyrics_providers`).

## AI translation

`infrastructure/translate.rs` calls an OpenAI-compatible chat-completions endpoint (hosted, or a
local Ollama) with BYOK settings from `config.json`:
`translation_base_url`, `translation_api_key`, `translation_model`,
`translation_language`, `translation_prompt`. The Settings picker can fetch the
server's model list into `translation_models`.

`TranslateDialog` collects language + prompt and opens the result in the
custom-lyrics editor under the target language. Cancel aborts the in-flight
request; Hide dismisses the popup but leaves the request running
(`translation_requests` lives outside the dialog, at most one per pane), and every
reply is matched by request id so a cancelled or superseded translation is
dropped.
