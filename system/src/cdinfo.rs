//! Naming an audio CD from its table of contents, as MusicBrainz Picard
//! does: the track offsets make a disc ID, MusicBrainz says which release
//! has that ID (album, artist, track titles) and the Cover Art Archive has
//! its front cover. Needs a console that's online (the Slim, or the
//! Network module); answers are kept in `<data dir>/cdinfo/` so a disc is
//! only looked up once.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::drive::{Source, Track};

/// What the lookup found.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Found {
    pub album: String,
    pub artist: String,
    pub titles: Vec<String>,
    /// MusicBrainz release ID.
    pub release: String,
    #[serde(skip)]
    pub cover: Option<Vec<u8>>,
}

pub type Pending = Arc<Mutex<Option<Option<Found>>>>;

/// Pre-gap of the first track: TOC addresses count from here.
const LEAD_IN: u32 = 150;
/// The gap between an Enhanced CD's audio session and its data track.
const SESSION_GAP: u32 = 11_400;

/// The MusicBrainz disc ID of a CD's audio session, from LBA track starts
/// (as the drive's TOC gives them) and the lead-out.
pub fn disc_id(tracks: &[Track], leadout: u32) -> Option<String> {
    let mut audio: Vec<&Track> = tracks.iter().collect();
    let mut leadout = leadout;
    // Enhanced CD: the data track at the end isn't part of the audio disc
    if audio.len() > 1 && !audio.last()?.audio {
        leadout = audio.last()?.start.checked_sub(SESSION_GAP)?;
        audio.pop();
    }
    if audio.is_empty() || audio.iter().any(|t| !t.audio) {
        return None;
    }
    let first = audio.first()?.number;
    let last = audio.last()?.number;
    let mut s = format!("{first:02X}{last:02X}{:08X}", leadout + LEAD_IN);
    for i in 1..=99u8 {
        let off = audio.iter().find(|t| t.number == i).map(|t| t.start + LEAD_IN).unwrap_or(0);
        s.push_str(&format!("{off:08X}"));
    }
    let digest = sha1_smol::Sha1::from(s.as_bytes()).digest().bytes();
    let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
    Some(b64.replace('+', ".").replace('/', "_").replace('=', "-"))
}

/// Only discs with a real table of contents have a disc ID: a drive, or a
/// cue sheet ripped from one. Folders of files are named by their tags.
pub fn id_for(src: &Source, tracks: &[Track]) -> Option<String> {
    let real = match src {
        Source::Device(_) => true,
        Source::Image(p) => p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cue")),
        Source::Folder(_) => false,
    };
    if !real {
        return None;
    }
    let lead = match src {
        Source::Image(p) => crate::cue::parse(p)?.leadout,
        _ => tracks.last().map(|t| t.start + t.sectors)?,
    };
    disc_id(tracks, lead)
}

fn cache_dir() -> Option<PathBuf> {
    crate::config::data_dir().map(|d| d.join("cdinfo"))
}

/// A disc looked up before: what was found, and its cover image file.
pub fn cached(id: &str) -> Option<(Found, Option<PathBuf>)> {
    let dir = cache_dir()?;
    let found: Found = serde_json::from_slice::<Option<Found>>(&std::fs::read(dir.join(format!("{id}.json"))).ok()?).ok()??;
    let jpg = dir.join(format!("{id}.jpg"));
    Some((found, jpg.exists().then_some(jpg)))
}

fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_body(Some(Duration::from_secs(20)))
        .user_agent("IntellaTandem/2.00 (console simulator)")
        .build()
        .new_agent()
}

#[derive(Deserialize)]
struct Credit {
    name: String,
    #[serde(default)]
    joinphrase: String,
}

#[derive(Deserialize)]
struct MbTrack {
    title: String,
}

#[derive(Deserialize)]
struct MbDisc {
    id: String,
}

#[derive(Deserialize)]
struct Medium {
    #[serde(default)]
    discs: Vec<MbDisc>,
    #[serde(default)]
    tracks: Vec<MbTrack>,
}

#[derive(Deserialize)]
struct Release {
    id: String,
    title: String,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<Credit>,
    #[serde(default)]
    media: Vec<Medium>,
}

#[derive(Deserialize)]
struct DiscReply {
    #[serde(default)]
    releases: Vec<Release>,
}

fn fetch(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, ureq::Error> {
    use std::io::Read;
    let mut last = None;
    // MusicBrainz asks for one request a second, and says 503 when busy
    for attempt in 0..3 {
        match agent.get(url).call() {
            Ok(mut r) => {
                let mut out = Vec::new();
                r.body_mut().as_reader().take(4 << 20).read_to_end(&mut out)?;
                return Ok(out);
            }
            Err(ureq::Error::StatusCode(503)) => {
                std::thread::sleep(Duration::from_millis(1200 * (attempt + 1)));
                last = Some(ureq::Error::StatusCode(503));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap())
}

/// Ask MusicBrainz about a disc ID (and the Cover Art Archive for its art).
/// Err means it couldn't be asked; Ok(None) that nobody knows the disc.
fn ask(id: &str) -> Result<Option<Found>, ()> {
    let agent = agent();
    let url = format!("https://musicbrainz.org/ws/2/discid/{id}?fmt=json&inc=recordings+artist-credits");
    let body = match fetch(&agent, &url) {
        Ok(b) => b,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(_) => return Err(()),
    };
    let reply: DiscReply = serde_json::from_slice(&body).map_err(|_| ())?;
    let Some(rel) = reply.releases.into_iter().next() else { return Ok(None) };
    let Some(medium) = rel.media.iter().find(|m| m.discs.iter().any(|d| d.id == id)).or(rel.media.first()) else { return Ok(None) };
    let artist: String = rel.artist_credit.iter().map(|c| format!("{}{}", c.name, c.joinphrase)).collect();
    let titles = medium.tracks.iter().map(|t| t.title.clone()).collect();
    let cover = fetch(&agent, &format!("https://coverartarchive.org/release/{}/front-250", rel.id)).ok();
    Ok(Some(Found { album: rel.title, artist, titles, release: rel.id, cover }))
}

/// Look a disc up in the background. The answer (None if it isn't known)
/// appears in the returned slot.
pub fn look_up(id: String) -> Pending {
    let slot: Pending = Arc::new(Mutex::new(None));
    let out = slot.clone();
    std::thread::Builder::new()
        .name("cdinfo".into())
        .spawn(move || {
            let dir = cache_dir();
            let json = dir.as_ref().map(|d| d.join(format!("{id}.json")));
            let jpg = dir.as_ref().map(|d| d.join(format!("{id}.jpg")));
            // asked before?
            if let Some(found) = json.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<Option<Found>>(&b).ok()) {
                let found = found.map(|mut f| {
                    f.cover = jpg.as_ref().and_then(|p| std::fs::read(p).ok());
                    f
                });
                *out.lock().unwrap() = Some(found);
                return;
            }
            let Ok(found) = ask(&id) else {
                // offline or the server's busy: try again next time the disc goes in
                *out.lock().unwrap() = Some(None);
                return;
            };
            if let (Some(dir), Some(json)) = (&dir, &json) {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::fs::write(json, serde_json::to_vec(&found).unwrap_or_default());
                if let (Some(f), Some(jpg)) = (&found, &jpg) {
                    if let Some(c) = &f.cover {
                        let _ = std::fs::write(jpg, c);
                    }
                }
            }
            *out.lock().unwrap() = Some(found);
        })
        .expect("cdinfo thread");
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn musicbrainz_example() {
        // The worked example from the MusicBrainz disc ID documentation.
        let starts = [150u32, 15363, 32314, 46592, 63414, 80489];
        let tracks: Vec<Track> = starts
            .iter()
            .enumerate()
            .map(|(i, &s)| Track { number: i as u8 + 1, start: s - 150, sectors: 0, audio: true })
            .collect();
        assert_eq!(disc_id(&tracks, 95462 - 150).as_deref(), Some("49HHV7Eb8UKF3aQiNmu1GR8vKTY-"));
    }
}
