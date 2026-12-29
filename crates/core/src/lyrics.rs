//! The words of a song and when each line of them is sung.
use crate::search::encode;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Seconds from the start.
    pub at: f64,
    /// Empty while nobody sings.
    pub text: String,
}
/// One recording of a song.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub duration: f64,
    pub lines: Arc<[Line]>,
}

/// Seconds in `mm:ss`, `mm:ss.xx` or `mm:ss:xx`.
fn time(s: &str) -> Option<f64> {
    let (m, rest) = s.split_once(':')?;
    let m: u32 = m.trim().parse().ok()?;
    let s: f64 = rest.trim().replacen(':', ".", 1).parse().ok()?;
    (s.is_finite() && (0.0..60.0).contains(&s)).then_some(m as f64 * 60.0 + s)
}
/// What is sung in a line. Some files also say when each word is, as in `{agent:v1}<00:01.88>One <00:02.08>two`, and who sings it.
fn words(line: &str) -> String {
    let mut rest = line.trim();
    // Only at the beginning, and only what looks like such a mark: braces can be a part of the words.
    while let Some((mark, after)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
        let known = mark.split_once(':').is_some_and(|(k, v)| !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase()) && !v.contains(char::is_whitespace));
        if !known {
            break;
        }
        rest = after.trim_start();
    }
    let mut out = String::with_capacity(rest.len());
    while let Some(i) = rest.find(['<', '[']) {
        let close = if rest[i..].starts_with('<') { '>' } else { ']' };
        out.push_str(&rest[..i]);
        // A heart stays one, and so does what is only in brackets.
        let mark = rest[i + 1..].split_once(close).filter(|(t, _)| time(t).is_some());
        rest = mark.map_or(&rest[i + 1..], |(_, after)| after);
        if mark.is_none() {
            out.push(if close == '>' { '<' } else { '[' });
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Whether a file says when each word is sung. Those are made for karaoke, for songs that the players themselves have no words of.
fn by_word(lrc: &str) -> bool {
    lrc.split('<').skip(1).any(|r| r.split_once('>').is_some_and(|(t, _)| time(t).is_some()))
}
/// Lines like `[01:02.50] words`, with several times in front if they are sung again.
pub fn parse(lrc: &str) -> Vec<Line> {
    let (mut out, mut offset) = (vec![], 0.0);
    for l in lrc.lines() {
        let (mut rest, mut times) = (l.trim(), vec![]);
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = time(tag) {
                times.push(t);
            } else if let Some(ms) = tag.strip_prefix("offset:").and_then(|o| o.trim().parse::<i32>().ok()) {
                offset = ms as f64 / 1000.0;
            } else {
                break;
            }
            rest = after.trim_start();
        }
        if !times.is_empty() {
            let text = words(rest);
            out.extend(times.into_iter().map(|at| Line { at, text: text.clone() }));
        }
    }
    // A positive offset means the words come sooner.
    out.iter_mut().for_each(|l| l.at = (l.at - offset).max(0.0));
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

/// The title without what shops and video sites add to it.
fn plain(title: &str) -> String {
    const WORDS: [&str; 8] = ["feat", "featuring", "ft", "audio", "áudio", "explicit", "4k", "hd"];
    const BEGINNINGS: [&str; 7] = ["official", "video", "vídeo", "clipe", "lyric", "remaster", "visuali"];
    let extra = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| WORDS.contains(&w) || BEGINNINGS.iter().any(|b| w.starts_with(b)));
    let mut t = title.trim().to_string();
    while let Some(open) = t.char_indices().filter(|c| matches!(c.1, '(' | '[')).map(|c| c.0).find(|i| extra(t[*i..].split([')', ']']).next().unwrap_or(""))) {
        let end = t[open..].find([')', ']']).map_or(t.len(), |e| open + e + 1);
        t.replace_range(open..end, "");
    }
    if let Some((song, more)) = t.rsplit_once(" - ") {
        if extra(more) {
            t = song.to_string();
        }
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        title.trim().to_string()
    } else {
        t
    }
}
/// Where to ask for a song; `None` for what is hardly one.
pub fn address(title: &str, artist: &str, duration: f64) -> Option<String> {
    let artist = artist.trim().trim_end_matches(" - Topic").trim_end_matches("VEVO").trim();
    if title.trim().is_empty() || artist.is_empty() || duration > 0.0 && !(40.0..1200.0).contains(&duration) {
        return None;
    }
    // Video sites put the artist in front, and some channels leave out the spaces of the name. This goes before
    // anything else is cut away: "Video Games" behind it is the song.
    let name = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
    let (artist, title) = title.split_once(" - ").filter(|(a, _)| name(a) == name(artist)).unwrap_or((artist, title));
    Some(format!("https://lrclib.net/api/search?track_name={}&artist_name={}", encode(&plain(title)), encode(artist.trim())))
}
/// The recordings in an answer that say when each line is sung. Not those for karaoke: then there are no words.
pub fn songs(json: &str) -> Vec<Song> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let song = |x: &Value| {
        let lines = parse(x["syncedLyrics"].as_str().filter(|l| !by_word(l))?);
        (lines.len() > 1).then_some(Song { duration: x["duration"].as_f64()?, lines: lines.into() })
    };
    v.as_array().into_iter().flatten().filter_map(song).collect()
}
/// The recording that is as long as what is playing. In another one the words would come at the wrong time.
pub fn pick(songs: &[Song], duration: f64) -> Option<&Song> {
    let off = |s: &Song| (s.duration - duration).abs();
    songs.iter().filter(|s| duration > 0.0 && off(s) <= 3.0).min_by(|a, b| off(a).total_cmp(&off(b)))
}
/// Break a line into as few rows as it needs, all of them about as long. `None` if it needs more than `most`, or has no
/// spaces to break it at. `wide` tells how wide a text is.
pub fn rows(line: &str, room: f32, most: usize, wide: impl Fn(&str) -> f32) -> Option<String> {
    let words: Vec<_> = line.split_whitespace().map(|w| (w, wide(w))).collect();
    let widest = words.iter().map(|w| w.1).fold(0.0, f32::max);
    if words.is_empty() || widest > room {
        return None;
    }
    let space = wide(" ");
    let fill = |room: f32| {
        let (mut out, mut x) = (vec![String::new()], 0.0);
        for (word, w) in &words {
            let row = out.last_mut().unwrap();
            if row.is_empty() {
                x = *w;
            } else if x + space + w <= room {
                row.push(' ');
                x += space + w;
            } else {
                out.push(word.to_string());
                x = *w;
                continue;
            }
            row.push_str(word);
        }
        out
    };
    let mut best = fill(room);
    if best.len() > most {
        return None;
    }
    // Narrower, as long as that takes no further row.
    let mut room = room - 4.0;
    while room >= widest {
        let next = fill(room);
        if next.len() > best.len() {
            break;
        }
        (best, room) = (next, room - 4.0);
    }
    Some(best.join("\n"))
}
/// The line at `t`, unless the first one is still to come.
pub fn line_at(lines: &[Line], t: f64) -> Option<usize> {
    lines.partition_point(|l| l.at <= t).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_lines_in_order() {
        let l = parse("[ar:Somebody]\n[00:12.50] First\n[01:02.00][00:30:25] Again \n[00:20.00]\nno time\n[99] [00:61.0] odd\n[00:01.5");
        let want = [(12.5, "First"), (20.0, ""), (30.25, "Again"), (62.0, "Again")];
        assert_eq!(l, want.map(|(at, text)| Line { at, text: text.into() }));
        assert_eq!(parse("[offset:500]\n[00:02.00]a\n[00:00.10]b").iter().map(|l| l.at).collect::<Vec<_>>(), [0.0, 1.5]);
        assert_eq!([0.0, 12.5, 29.0, 500.0].map(|t| line_at(&l, t)), [None, Some(0), Some(1), Some(3)]);
    }
    #[test]
    fn a_long_line_goes_into_rows_of_the_same_length() {
        let wide = |s: &str| s.chars().count() as f32 * 7.0;
        let rows = |s: &str, most| rows(s, 210.0, most, wide);
        assert_eq!(rows("Lamps along the harbour", 2).as_deref(), Some("Lamps along the harbour"));
        // Not one word alone in the second row.
        assert_eq!(rows("Lamps along the harbour swaying", 2).as_deref(), Some("Lamps along the\nharbour swaying"));
        let long = "All the windows are glowing over the harbour and someone waves goodbye in the rain";
        assert_eq!(rows(long, 2), None);
        let three = rows(long, 3).unwrap();
        assert_eq!((three.lines().count(), three.replace('\n', " ").as_str()), (3, long));
        assert!(three.lines().all(|l| wide(l) <= 210.0));
        assert_eq!((rows("", 2), rows("\u{6e2f}".repeat(40).as_str(), 2)), (None, None), "nothing to break it at");
    }
    #[test]
    fn leaves_out_when_each_word_is_sung() {
        for (line, want) in [
            ("{agent:v1}<00:01.88>One <00:02.08>two <00:02.52>three, <00:03.50>four", "One two three, four"),
            ("{agent:v2} <00:10.10> One  <00:10.20> two <00:10.74>", "One two"),
            // Nobody puts spaces there in Japanese.
            ("<00:01.00>\u{6b4c}<00:01.50>\u{8a5e}", "\u{6b4c}\u{8a5e}"),
            ("One [00:02.08]two [00:02.52]three", "One two three"),
            // What is no time belongs to the words.
            ("<00:05.28>I <00:05.44><3 <00:05.60>you", "I <3 you"),
            ("One <two> [three] {four} <", "One <two> [three] {four} <"),
            ("{four: five} six", "{four: five} six"),
            ("{agent:v1}", ""),
            ("<00:01.00>\u{102}m <00:02.00>ch\u{e3}", "\u{102}m ch\u{e3}"),
        ] {
            assert_eq!(words(line), want, "{line}");
            assert_eq!(parse(&format!("[00:01.88]{line}")), [Line { at: 1.88, text: want.into() }]);
        }
    }
    #[test]
    fn asks_for_the_song_itself() {
        for (title, want) in [
            ("Song (feat. Other) [Official Video]", "Song"),
            ("Song - 2011 Remaster", "Song"),
            ("Song (Part 2)", "Song (Part 2)"),
            ("Song - Live", "Song - Live"),
            ("Canção (Clipe Oficial", "Canção"),
            ("(Official Video)", "(Official Video)"),
            ("Song (Defeated)", "Song (Defeated)"),
            ("Song (Remastered 2009) [HD]", "Song"),
        ] {
            assert_eq!(plain(title), want);
        }
        assert_eq!(address("Band - A Song (Official Audio)", "Band - Topic", 200.0).unwrap(), "https://lrclib.net/api/search?track_name=A%20Song&artist_name=Band");
        // The words that are cut away can also be a part of the song.
        assert_eq!(address("A Band - Video Games (Official Video)", "A Band", 200.0).unwrap(), "https://lrclib.net/api/search?track_name=Video%20Games&artist_name=A%20Band");
        // Such channels are written without spaces.
        assert_eq!(address("A Band - Song", "ABandVEVO", 200.0).unwrap(), "https://lrclib.net/api/search?track_name=Song&artist_name=A%20Band");
        assert_eq!((address("Talk", "", 200.0), address("Talk", "Channel", 5000.0), address(" ", "x", 200.0)), (None, None, None));
    }
    #[test]
    fn takes_the_recording_of_the_same_length() {
        let s = songs(
            r#"[{"duration":200.0,"syncedLyrics":"[00:01.00]a\n[00:02.00]b"},{"duration":203.4,"syncedLyrics":"[00:03.00]c\n[00:04.00]d"},{"duration":201,"syncedLyrics":null},{"duration":201,"syncedLyrics":""}]"#,
        );
        assert_eq!(s.len(), 2);
        assert_eq!([199.0, 202.9, 210.0, 0.0].map(|d| pick(&s, d).map(|s| s.lines[0].text.as_str())), [Some("a"), Some("c"), None, None]);
        assert!(songs("<html>").is_empty());
        // One for karaoke is left out, but not another one of the same song.
        let s = songs(r#"[{"duration":200.0,"syncedLyrics":"[00:01.00]{agent:v1}<00:01.00>a\n[00:02.00]<00:02.00>b"},{"duration":200.0,"syncedLyrics":"[00:01.00]I <3 you\n[00:02.00]d"}]"#);
        assert_eq!(s.iter().map(|s| s.lines[0].text.as_str()).collect::<Vec<_>>(), ["I <3 you"]);
    }
}
