//! Music files standing in for CD tracks: an album folder of FLAC, MP3, Ogg,
//! M4A or WAV plays as an audio CD. Tags give the track titles and album; the
//! cover comes from the files themselves or a cover/folder image beside them.

use std::path::{Path, PathBuf};

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTag};

pub const EXTENSIONS: [&str; 7] = ["wav", "flac", "mp3", "ogg", "oga", "m4a", "opus"];

pub fn is_music(p: &Path) -> bool {
    p.extension().is_some_and(|x| EXTENSIONS.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

#[derive(Clone, Debug, Default)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track: Option<u64>,
    /// Length in 44.1 kHz frames, if the file says.
    pub frames: Option<u64>,
}

fn open(path: &Path) -> Result<Box<dyn FormatReader>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(x) = path.extension() {
        hint.with_extension(&x.to_string_lossy());
    }
    symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| e.to_string())
}

/// Tags and length, without decoding the audio.
pub fn tags(path: &Path) -> Tags {
    let mut t = Tags::default();
    let Ok(mut fmt) = open(path) else { return t };
    if let Some(track) = fmt.default_track(TrackType::Audio) {
        let rate = track.codec_params.as_ref().and_then(|c| c.audio()).and_then(|a| a.sample_rate);
        if let (Some(n), Some(rate)) = (track.num_frames, rate) {
            t.frames = Some(n * 44_100 / rate.max(1) as u64);
        }
    }
    let mut meta = fmt.metadata();
    if let Some(rev) = meta.skip_to_latest() {
        let all = rev.media.tags.iter().chain(rev.per_track.iter().flat_map(|p| p.metadata.tags.iter()));
        for tag in all {
            match &tag.std {
                Some(StandardTag::TrackTitle(s)) => t.title.get_or_insert_with(|| s.to_string()),
                Some(StandardTag::Artist(s)) => t.artist.get_or_insert_with(|| s.to_string()),
                Some(StandardTag::Album(s)) => t.album.get_or_insert_with(|| s.to_string()),
                Some(StandardTag::AlbumArtist(s)) => t.album_artist.get_or_insert_with(|| s.to_string()),
                Some(StandardTag::TrackNumber(n)) => {
                    t.track.get_or_insert(*n);
                    continue;
                }
                _ => continue,
            };
        }
    }
    t
}

/// The front cover embedded in a music file (encoded image bytes).
pub fn embedded_cover(path: &Path) -> Option<Vec<u8>> {
    let mut fmt = open(path).ok()?;
    let mut meta = fmt.metadata();
    let rev = meta.skip_to_latest()?;
    let visuals: Vec<_> = rev.media.visuals.iter().chain(rev.per_track.iter().flat_map(|p| p.metadata.visuals.iter())).collect();
    let front = visuals
        .iter()
        .find(|v| matches!(v.usage, Some(symphonia::core::meta::StandardVisualKey::FrontCover)))
        .or(visuals.first())?;
    Some(front.data.to_vec())
}

/// A whole file decoded to 44.1 kHz stereo.
pub fn decode(path: &Path) -> Result<Vec<[f32; 2]>, String> {
    let mut fmt = open(path)?;
    let track = fmt.default_track(TrackType::Audio).ok_or("no audio")?;
    let params = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or("no audio")?.clone();
    let id = track.id;
    let mut dec = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(|e| e.to_string())?;
    let mut frames: Vec<[f32; 2]> = Vec::new();
    let mut rate = params.sample_rate.unwrap_or(44_100);
    let mut buf: Vec<f32> = Vec::new();
    loop {
        let packet = match fmt.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::ResetRequired) => break,
            Err(e) => {
                if frames.is_empty() {
                    return Err(e.to_string());
                }
                break;
            }
        };
        if packet.track_id != id {
            continue;
        }
        match dec.decode(&packet) {
            Ok(b) => {
                rate = b.spec().rate();
                let ch = b.spec().channels().count().max(1);
                buf.resize(b.samples_interleaved(), 0.0);
                b.copy_to_slice_interleaved(&mut buf);
                frames.extend(buf.chunks_exact(ch).map(|f| [f[0], if ch > 1 { f[1] } else { f[0] }]));
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(resample(frames, rate))
}

/// Linear resampling to 44.1 kHz (what the CD transport runs at).
pub fn resample(frames: Vec<[f32; 2]>, rate: u32) -> Vec<[f32; 2]> {
    if rate == 44_100 || frames.is_empty() {
        return frames;
    }
    let step = rate as f64 / 44_100.0;
    let n = (frames.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let j = x as usize;
            let f = (x - j as f64) as f32;
            let a = frames[j];
            let b = frames[(j + 1).min(frames.len() - 1)];
            [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
        })
        .collect()
}

/// The tracks of an album folder, in order: by track number when every file
/// has one, else by name.
pub fn folder_tracks(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_music(p)).collect())
        .unwrap_or_default();
    files.sort();
    files
}

/// A cover image beside the tracks (cover.jpg, folder.png, front.jpg...).
pub fn folder_cover(dir: &Path) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut imgs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| ["jpg", "jpeg", "png"].iter().any(|e| x.eq_ignore_ascii_case(e))))
        .collect();
    imgs.sort();
    let rank = |p: &PathBuf| {
        let n = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        ["cover", "folder", "front", "album"].iter().position(|k| n.contains(k)).unwrap_or(9)
    };
    imgs.into_iter().min_by_key(rank)
}

/// Decode a JPEG or PNG and scale it to fit `size` (square), as a pixmap.
pub fn load_image(bytes: &[u8], size: u32) -> Option<tiny_skia::Pixmap> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = img.resize_to_fill(size, size, image::imageops::FilterType::Triangle).to_rgba8();
    let mut pix = tiny_skia::Pixmap::new(img.width(), img.height())?;
    for (d, s) in pix.pixels_mut().iter_mut().zip(img.pixels()) {
        *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
    }
    Some(pix)
}

/// Load a disc's cover art at `size` pixels square.
pub fn load_cover(c: &crate::drive::Cover, size: u32) -> Option<tiny_skia::Pixmap> {
    let bytes = match c {
        crate::drive::Cover::File(p) => std::fs::read(p).ok()?,
        crate::drive::Cover::Embedded(p) => embedded_cover(p)?,
        crate::drive::Cover::Bytes(b) => b.to_vec(),
    };
    load_image(&bytes, size)
}
