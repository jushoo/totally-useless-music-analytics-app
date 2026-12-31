/// Normalized track metadata with a deterministic cross-app matching key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTrack {
    pub title: String,
    pub artist: String,
    pub canonical_key: String,
}

/// Normalize raw track title and artist metadata across Spotify, YouTube, and local players.
pub fn normalize_track(raw_title: &str, raw_artist: &str) -> NormalizedTrack {
    let mut artist = clean_artist(raw_artist);
    let mut title = strip_noise_suffixes(raw_title);

    if let Some((split_artist, split_title)) = try_split_artist_title(&title, &artist) {
        artist = clean_artist(split_artist);
        title = strip_noise_suffixes(split_title);
    }

    let artist = collapse_whitespace(&artist);
    let title = collapse_whitespace(&title);
    let canonical_key = format!("{}::{}", slug_key(&artist), slug_key(&title));

    NormalizedTrack {
        title,
        artist,
        canonical_key,
    }
}

fn clean_artist(raw: &str) -> String {
    let trimmed = raw.trim();
    for suffix in [" - Topic", " – Topic", " — Topic"] {
        if let Some(base) = trimmed.strip_suffix(suffix) {
            return base.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn strip_noise_suffixes(raw: &str) -> String {
    let mut out = raw.trim().to_string();

    loop {
        let before = out.clone();

        // Strip trailing parenthesized or bracketed noise descriptors.
        if let Some(stripped) = strip_trailing_tag(&out) {
            out = stripped.trim().to_string();
            continue;
        }

        // Strip Spotify-style trailing " - Remastered 2011" / " - 2009 Remaster".
        if let Some(idx) = out.rfind(" - ") {
            let tail = out[idx + 3..].trim();
            if is_noise_descriptor(tail) {
                out = out[..idx].trim().to_string();
                continue;
            }
        }

        if out == before {
            break;
        }
    }

    out
}

fn strip_trailing_tag(input: &str) -> Option<&str> {
    let trimmed = input.trim_end();
    let (open, close) = if trimmed.ends_with(')') {
        ('(', ')')
    } else if trimmed.ends_with(']') {
        ('[', ']')
    } else {
        return None;
    };

    let without_close = trimmed.strip_suffix(close)?;
    let start = without_close.rfind(open)?;
    let inner = without_close[start + open.len_utf8()..].trim();
    if is_noise_descriptor(inner) {
        Some(&without_close[..start])
    } else {
        None
    }
}

fn is_noise_descriptor(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    let exact = matches!(
        lower.as_str(),
        "official video"
            | "official music video"
            | "official audio"
            | "official lyric video"
            | "official visualizer"
            | "audio"
            | "video"
            | "lyrics"
            | "lyric video"
            | "visualizer"
            | "hd"
            | "hq"
            | "4k"
            | "mv"
            | "m/v"
            | "music video"
            | "explicit"
            | "clean"
            | "remaster"
            | "remastered"
    );
    if exact {
        return true;
    }

    let words: Vec<&str> = lower.split_whitespace().collect();
    if words.is_empty() {
        return false;
    }

    let has_remaster = words
        .iter()
        .any(|w| *w == "remaster" || *w == "remastered");
    let has_year_or_version = words
        .iter()
        .all(|w| *w == "remaster" || *w == "remastered" || *w == "version" || *w == "edition" || is_year(w));
    if has_remaster && has_year_or_version {
        return true;
    }

    lower.starts_with("official ") && (lower.contains("video") || lower.contains("audio") || lower.contains("visualizer"))
}

fn is_year(token: &str) -> bool {
    token.len() == 4 && token.chars().all(|c| c.is_ascii_digit())
}

fn try_split_artist_title<'a>(title: &'a str, artist: &str) -> Option<(&'a str, &'a str)> {
    let (lhs, rhs) = title.split_once(" - ")?;
    let lhs = lhs.trim();
    let rhs = rhs.trim();
    if lhs.is_empty() || rhs.is_empty() {
        return None;
    }

    let lhs_key = slug_key(lhs);
    let artist_key = slug_key(artist);

    let artist_looks_generic = artist_key.is_empty()
        || artist_key.contains("official")
        || artist_key.contains("vevo")
        || artist_key.contains("records")
        || artist_key.contains("youtube");

    let artist_matches_prefix = !artist_key.is_empty()
        && (artist_key == lhs_key
            || artist_key.starts_with(&lhs_key)
            || lhs_key.starts_with(&artist_key));

    if artist_looks_generic || artist_matches_prefix {
        Some((lhs, rhs))
    } else {
        None
    }
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn slug_key(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;

    for ch in input.chars().flat_map(|c| c.to_lowercase()) {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }

    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_spotify_remaster_and_youtube_official_video() {
        let spotify = normalize_track("Bohemian Rhapsody - Remastered 2011", "Queen");
        let youtube = normalize_track("Queen - Bohemian Rhapsody (Official Video)", "Queen Official");

        assert_eq!(spotify.title, "Bohemian Rhapsody");
        assert_eq!(spotify.artist, "Queen");
        assert_eq!(youtube.title, "Bohemian Rhapsody");
        assert_eq!(youtube.artist, "Queen");
        assert_eq!(spotify.canonical_key, youtube.canonical_key);
    }

    #[test]
    fn strips_youtube_topic_suffix() {
        let yt_music = normalize_track("Nights", "Frank Ocean - Topic");
        let spotify = normalize_track("Nights", "Frank Ocean");

        assert_eq!(yt_music.artist, "Frank Ocean");
        assert_eq!(yt_music.canonical_key, spotify.canonical_key);
    }

    #[test]
    fn strips_multiple_noise_tags() {
        let track = normalize_track("Midnight City [Lyrics] (Official Audio) (HD)", "M83");
        assert_eq!(track.title, "Midnight City");
        assert_eq!(track.artist, "M83");
        assert_eq!(track.canonical_key, "m83::midnight city");
    }

    #[test]
    fn preserves_regular_tracks_and_live_qualifier() {
        let studio = normalize_track("Everlong", "Foo Fighters");
        let live = normalize_track("Everlong (Live)", "Foo Fighters");

        assert_eq!(studio.canonical_key, "foo fighters::everlong");
        assert_eq!(live.canonical_key, "foo fighters::everlong live");
        assert_ne!(studio.canonical_key, live.canonical_key);
    }

    #[test]
    fn does_not_split_unrelated_hyphenated_title() {
        let track = normalize_track("One - Two", "Some Artist");
        assert_eq!(track.artist, "Some Artist");
        assert_eq!(track.title, "One - Two");
    }
}
