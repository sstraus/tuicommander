//! Notification sound playback via the system audio output (rodio).
//!
//! Generates tones natively to bypass WebKit AudioContext restrictions.
//! Each note uses a custom Source with selectable waveform (sine/triangle)
//! and an integrated ADSR amplitude envelope for smooth, click-free playback.
//!
//! On desktop the user may pick a WAV or Ogg Vorbis file per notification type.
//! The file plays instead of the tone, capped at [`MAX_SOUND_FILE_DURATION`];
//! The part that plays is decoded before playback starts, so a file that cannot
//! be opened or decoded falls back to the built-in tone. A new sound ends the
//! one still playing once it is ready to play: sounds never overlap, and a
//! replacement that fails never cuts the current one.

use rodio::cpal::traits::HostTrait;
use rodio::{DeviceTrait, Player, Source};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::num::NonZero;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const SAMPLE_RATE: u32 = 48_000;
/// Keep the device fed with zeroes after the audible source ends. Without this,
/// CoreAudio can tear down the short-lived stream on a non-silent hardware
/// buffer boundary and produce a click after the chime.
const OUTPUT_SETTLE_DURATION: Duration = Duration::from_millis(100);
/// Longest a sound file may play. A notification is a short cue, so a long
/// file must not keep playing after the user has already looked.
pub(crate) const MAX_SOUND_FILE_DURATION: Duration = Duration::from_secs(4);
/// Fade before the cut, so a file longer than the cap ends without a click.
const SOUND_FILE_CUT_FADE: Duration = Duration::from_millis(150);
/// Fade of a sound that a newer one ends, so the change has no click.
const NEXT_SOUND_FADE: Duration = Duration::from_millis(20);
/// Most samples kept from one file: the cap at 192 kHz with 8 channels, about
/// 25 MB. The cap is a length in time, so a header that claims a huge sample
/// rate or channel count would otherwise make the decoded part huge in memory.
const MAX_DECODED_SAMPLES: usize = MAX_SOUND_FILE_DURATION.as_secs() as usize * 192_000 * 8;

/// Notification sound types — mirrors the TypeScript `NotificationSound` union.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum NotificationSound {
    Question,
    Completion,
    Error,
    Warning,
    Info,
    Attention,
}

/// Waveform shape for tone generation.
#[derive(Debug, Clone, Copy)]
enum Waveform {
    Sine,
    Triangle,
}

/// A single note in a sound sequence.
struct Note {
    frequency: f32,
    duration: Duration,
    waveform: Waveform,
}

/// A sequence of notes with a gap between them.
struct SoundSequence {
    notes: Vec<Note>,
    gap: Duration,
    /// Per-sequence attenuation applied on top of the user's volume.
    gain: f32,
}

/// Get the sound definition for a notification type.
/// Waveform choices match the original Web Audio implementation:
/// sine for melodic sounds, triangle for warmer/softer tones.
fn sound_sequence(sound: NotificationSound) -> SoundSequence {
    match sound {
        // Gentle two-note ascending chime: C5 -> E5
        NotificationSound::Question => SoundSequence {
            notes: vec![
                Note {
                    frequency: 523.0,
                    duration: Duration::from_millis(120),
                    waveform: Waveform::Sine,
                },
                Note {
                    frequency: 659.0,
                    duration: Duration::from_millis(120),
                    waveform: Waveform::Sine,
                },
            ],
            gain: 1.0,
            gap: Duration::from_millis(30),
        },
        // Satisfying major triad arpeggio: C5 -> E5 -> G5
        NotificationSound::Completion => SoundSequence {
            notes: vec![
                Note {
                    frequency: 523.0,
                    duration: Duration::from_millis(100),
                    waveform: Waveform::Sine,
                },
                Note {
                    frequency: 659.0,
                    duration: Duration::from_millis(100),
                    waveform: Waveform::Sine,
                },
                Note {
                    frequency: 784.0,
                    duration: Duration::from_millis(100),
                    waveform: Waveform::Sine,
                },
            ],
            gain: 1.0,
            gap: Duration::from_millis(30),
        },
        // Low descending minor interval: E4 -> C4 (triangle = warmer)
        NotificationSound::Error => SoundSequence {
            notes: vec![
                Note {
                    frequency: 330.0,
                    duration: Duration::from_millis(150),
                    waveform: Waveform::Triangle,
                },
                Note {
                    frequency: 262.0,
                    duration: Duration::from_millis(150),
                    waveform: Waveform::Triangle,
                },
            ],
            gain: 1.0,
            gap: Duration::from_millis(40),
        },
        // Quick double-tap: A4 x 2 (triangle = softer)
        NotificationSound::Warning => SoundSequence {
            notes: vec![
                Note {
                    frequency: 440.0,
                    duration: Duration::from_millis(80),
                    waveform: Waveform::Triangle,
                },
                Note {
                    frequency: 440.0,
                    duration: Duration::from_millis(80),
                    waveform: Waveform::Triangle,
                },
            ],
            gain: 1.0,
            gap: Duration::from_millis(60),
        },
        // Soft single pluck: G5
        NotificationSound::Info => SoundSequence {
            notes: vec![Note {
                frequency: 784.0,
                duration: Duration::from_millis(80),
                waveform: Waveform::Sine,
            }],
            gain: 1.0,
            gap: Duration::ZERO,
        },
        // Callback motif: two quick G4 knocks followed by a longer E5 call.
        // Triangle waves remain audible across a room without the harsh odd
        // harmonics of the old square-wave buzzer. The repeated opening makes
        // the pattern unmistakable, while the longer rise supplies urgency.
        NotificationSound::Attention => SoundSequence {
            notes: vec![
                Note {
                    frequency: 392.0,
                    duration: Duration::from_millis(75),
                    waveform: Waveform::Triangle,
                },
                Note {
                    frequency: 392.0,
                    duration: Duration::from_millis(75),
                    waveform: Waveform::Triangle,
                },
                Note {
                    frequency: 659.0,
                    duration: Duration::from_millis(140),
                    waveform: Waveform::Triangle,
                },
            ],
            gain: 0.8,
            gap: Duration::from_millis(50),
        },
    }
}

// ---------------------------------------------------------------------------
// Custom rodio Source: waveform + integrated ADSR envelope
// ---------------------------------------------------------------------------

/// A tone source with selectable waveform and linear attack/release envelope.
///
/// The envelope ramps amplitude from 0 to `volume` over `attack_samples`,
/// holds at `volume` for the sustain region, then ramps down to 0 over
/// `release_samples`. Total duration = attack + sustain + release.
struct EnvelopedTone {
    sample_rate: u32,
    sample_index: u64,
    volume: f32,
    waveform: Waveform,
    attack_samples: u64,
    sustain_end: u64,
    total_samples: u64,
    /// Precomputed: sample_rate / frequency
    period: f32,
}

impl EnvelopedTone {
    fn new(frequency: f32, duration: Duration, volume: f32, waveform: Waveform) -> Self {
        let attack = Duration::from_millis(10);
        let release = Duration::from_millis(30);

        let attack_samples = (attack.as_secs_f64() * SAMPLE_RATE as f64) as u64;
        let release_samples = (release.as_secs_f64() * SAMPLE_RATE as f64) as u64;
        let duration_samples = (duration.as_secs_f64() * SAMPLE_RATE as f64) as u64;

        // Total = note duration + release tail (release extends beyond the note)
        let total_samples = duration_samples + release_samples;
        let sustain_end = duration_samples;

        Self {
            sample_rate: SAMPLE_RATE,
            sample_index: 0,
            volume,
            waveform,
            attack_samples,
            sustain_end,
            total_samples,
            period: SAMPLE_RATE as f32 / frequency,
        }
    }

    /// Compute the amplitude envelope at the current sample position.
    fn envelope(&self) -> f32 {
        let i = self.sample_index;
        if i < self.attack_samples {
            // Linear ramp up: 0 -> 1
            i as f32 / self.attack_samples as f32
        } else if i < self.sustain_end {
            // Full amplitude
            1.0
        } else {
            // Linear ramp down: 1 -> 0
            let release_len = self.total_samples - self.sustain_end;
            let last_release_index = release_len.saturating_sub(1);
            if last_release_index == 0 {
                return 0.0;
            }
            let release_pos = i - self.sustain_end;
            1.0 - (release_pos as f32 / last_release_index as f32)
        }
    }

    /// Generate one sample of the selected waveform at the given phase.
    fn waveform_sample(&self, phase: f32) -> f32 {
        match self.waveform {
            Waveform::Sine => (std::f32::consts::TAU * phase).sin(),
            // Triangle: rises from -1 to +1 in first half, falls back in second half
            Waveform::Triangle => 4.0 * (phase - (phase + 0.5).floor()).abs() - 1.0,
        }
    }
}

impl Iterator for EnvelopedTone {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.sample_index >= self.total_samples {
            return None;
        }

        let phase = (self.sample_index as f32 / self.period).fract();
        let sample = self.waveform_sample(phase);
        let amplitude = self.envelope() * self.volume;

        self.sample_index += 1;
        Some(sample * amplitude)
    }
}

impl Source for EnvelopedTone {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(1).expect("one channel is non-zero")
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(self.sample_rate).expect("sample rate is non-zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        let secs = self.total_samples as f64 / self.sample_rate as f64;
        Some(Duration::from_secs_f64(secs))
    }
}

// ---------------------------------------------------------------------------
// Sound files: decode, cap, fall back
// ---------------------------------------------------------------------------

type FileSource = rodio::Decoder<BufReader<File>>;

/// Open a sound file for playback. The decoder reads the header here, so a
/// file that is not audio fails now instead of playing silence. Only a regular
/// file is opened: opening a FIFO blocks until someone writes to it, a device
/// such as `/dev/zero` never ends, and a directory is no sound.
fn open_sound_file(path: &Path) -> Result<FileSource, String> {
    // Checked on the path first, so a device is not even opened.
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot open: {e}"))?;
    if !meta.is_file() {
        return Err("not a regular file".to_string());
    }
    rodio::Decoder::try_from(open_regular_file(path)?).map_err(|e| format!("cannot decode: {e}"))
}

/// Open `path` only if the opened file is a regular file. The check runs on
/// the opened handle, so a FIFO put in place of the file after the check on
/// the path is still refused. On Unix the open does not wait: a FIFO without
/// a writer would block it, and a regular file reads the same either way.
fn open_regular_file(path: &Path) -> Result<File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|e| format!("cannot open: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("cannot open: {e}"))?;
    if !meta.is_file() {
        return Err("not a regular file".to_string());
    }
    Ok(file)
}

/// The part of a sound file that plays: decoded, capped and faded.
type FileAudio = rodio::buffer::SamplesBuffer;

/// Decode the part of a file that plays, now and on the calling thread, not
/// later on the mixer. The work stops at the cap, however long the file is,
/// and at [`MAX_DECODED_SAMPLES`], however much audio the header claims.
/// A file that fails anywhere in that part, also with a decoder panic, falls
/// back to the tone like a file that fails at its header.
fn decode_capped<S: Source>(open: impl FnOnce() -> Result<S, String>) -> Result<FileAudio, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut source = CappedSource::new(open()?, MAX_SOUND_FILE_DURATION, SOUND_FILE_CUT_FADE);
        if !source.prime() {
            return Err("no audio".to_string());
        }
        let channels = source.channels();
        let sample_rate = source.sample_rate();
        let samples: Vec<rodio::Sample> = source.by_ref().take(MAX_DECODED_SAMPLES + 1).collect();
        if samples.len() > MAX_DECODED_SAMPLES {
            return Err("too much audio for a notification".to_string());
        }
        // One buffer has one format; a file that changes it would play garbled.
        if source.channels() != channels || source.sample_rate() != sample_rate {
            return Err("the audio format changes inside the file".to_string());
        }
        Ok(FileAudio::new(channels, sample_rate, samples))
    }))
    .unwrap_or_else(|_| Err("decoder panicked".to_string()))
}

/// Ends a source after `limit`. When the limit really cuts the sound, the
/// last `fade` before it fades out, so the cut is silent. A source that ends
/// on its own before the limit plays unchanged.
struct CappedSource<S> {
    inner: S,
    /// Seconds played so far; one sample of one channel per step.
    elapsed: f64,
    limit: f64,
    fade: f64,
    /// The first sample, read by [`CappedSource::prime`] before playback.
    first: Option<rodio::Sample>,
    /// The last `fade` before the limit, read ahead once playback reaches it.
    tail: Option<Tail>,
}

/// Samples read ahead up to the limit, already faded if the source goes on.
struct Tail {
    samples: VecDeque<rodio::Sample>,
    channels: rodio::ChannelCount,
    sample_rate: rodio::SampleRate,
}

impl<S: Source> CappedSource<S> {
    fn new(inner: S, limit: Duration, fade: Duration) -> Self {
        Self {
            inner,
            elapsed: 0.0,
            limit: limit.as_secs_f64(),
            fade: fade.min(limit).as_secs_f64(),
            first: None,
            tail: None,
        }
    }

    /// Read the first sample now; `false` when there is none. A file with a
    /// valid header but no audio (cut off while copying, for example) decodes
    /// to nothing and must play the tone instead of silence. The sample is
    /// kept, so a valid file plays unchanged.
    fn prime(&mut self) -> bool {
        let step = self.sample_step();
        self.first = self.inner.next();
        if self.first.is_some() {
            self.elapsed += step;
        }
        self.first.is_some()
    }

    /// Length of one interleaved sample in the current span.
    fn sample_step(&self) -> f64 {
        1.0 / (f64::from(self.inner.sample_rate().get()) * f64::from(self.inner.channels().get()))
    }

    /// Read the rest up to the limit. Only if the source still has sound after
    /// the limit is this a cut, and only then does the window fade out. The
    /// decoder's reported length is not trusted for this: not every file has one.
    fn read_tail(&mut self) -> Tail {
        let channels = self.inner.channels();
        let sample_rate = self.inner.sample_rate();
        let mut samples = VecDeque::new();
        let mut gains = Vec::new();
        while self.elapsed < self.limit {
            let step = self.sample_step();
            let Some(sample) = self.inner.next() else {
                // Ended on its own before the limit: nothing is cut.
                return Tail {
                    samples,
                    channels,
                    sample_rate,
                };
            };
            gains.push(((self.limit - self.elapsed) / self.fade) as rodio::Sample);
            samples.push_back(sample);
            self.elapsed += step;
        }
        if self.inner.next().is_some() {
            for (sample, gain) in samples.iter_mut().zip(gains) {
                *sample *= gain.min(1.0);
            }
        }
        Tail {
            samples,
            channels,
            sample_rate,
        }
    }
}

impl<S: Source> Iterator for CappedSource<S> {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<rodio::Sample> {
        if let Some(sample) = self.first.take() {
            return Some(sample);
        }
        if self.tail.is_none() {
            let remaining = self.limit - self.elapsed;
            if remaining <= 0.0 {
                return None;
            }
            if remaining > self.fade {
                let step = self.sample_step();
                let sample = self.inner.next()?;
                self.elapsed += step;
                return Some(sample);
            }
            self.tail = Some(self.read_tail());
        }
        self.tail.as_mut()?.samples.pop_front()
    }
}

impl<S: Source> Source for CappedSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        if let Some(tail) = &self.tail {
            return Some(tail.samples.len());
        }
        let left = ((self.limit - self.elapsed).max(0.0) / self.sample_step()).ceil() as usize;
        let first = usize::from(self.first.is_some());
        Some(
            self.inner
                .current_span_len()
                .map_or(left, |len| len.min(left))
                + first,
        )
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.tail
            .as_ref()
            .map_or_else(|| self.inner.channels(), |tail| tail.channels)
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.tail
            .as_ref()
            .map_or_else(|| self.inner.sample_rate(), |tail| tail.sample_rate)
    }

    fn total_duration(&self) -> Option<Duration> {
        let limit = Duration::from_secs_f64(self.limit);
        Some(self.inner.total_duration().map_or(limit, |d| d.min(limit)))
    }
}

// ---------------------------------------------------------------------------
// One sound at a time
// ---------------------------------------------------------------------------

/// Order of the requests: each sound takes the next number when it is requested.
static REQUESTED_SOUND: AtomicU64 = AtomicU64::new(0);
/// Number of the sound that plays now. A sound with a lower number ends.
static PLAYING_SOUND: AtomicU64 = AtomicU64::new(0);

/// A sound's place in the order of sounds.
#[derive(Clone, Copy)]
struct Turn {
    playing: &'static AtomicU64,
    number: u64,
}

impl Turn {
    /// Take the next number in the order of requests. Nothing ends yet: a
    /// replacement whose file or device fails must not cut the current sound.
    fn reserve(requested: &'static AtomicU64, playing: &'static AtomicU64) -> Self {
        Self {
            playing,
            number: requested.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }

    /// Start once the sound is ready to play. Every sound requested before it
    /// ends. `false` when a sound requested later already plays: this one is
    /// out of date and must not play at all.
    fn start(self) -> bool {
        self.playing.fetch_max(self.number, Ordering::Relaxed) < self.number
    }

    /// A sound requested later has started.
    fn is_over(self) -> bool {
        self.playing.load(Ordering::Relaxed) > self.number
    }
}

/// Plays a source until a newer sound starts. Then the source fades out over
/// `fade` and ends. The limit between two notifications is shorter than a
/// sound file may play, so the limit alone does not prevent an overlap.
struct UntilNextSound<S> {
    inner: S,
    turn: Turn,
    /// Seconds.
    fade: f64,
    gain: f64,
    started: bool,
}

impl<S: Source> UntilNextSound<S> {
    fn new(inner: S, turn: Turn, fade: Duration) -> Self {
        Self {
            inner,
            turn,
            fade: fade.as_secs_f64(),
            gain: 1.0,
            started: false,
        }
    }
}

impl<S: Source> Iterator for UntilNextSound<S> {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<rodio::Sample> {
        if self.turn.is_over() {
            // A later note of the same tone sequence must not start at all.
            if !self.started {
                return None;
            }
            let samples_per_second =
                f64::from(self.inner.sample_rate().get()) * f64::from(self.inner.channels().get());
            self.gain -= 1.0 / (self.fade * samples_per_second);
            if self.gain <= 0.0 {
                return None;
            }
        }
        self.started = true;
        Some(self.inner.next()? * self.gain as rodio::Sample)
    }
}

impl<S: Source> Source for UntilNextSound<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// What one notification plays.
enum Playback {
    File(FileAudio),
    Tones(SoundSequence),
}

/// Choose the user's file when it is set and has audio, else the built-in tone.
/// A moved, broken or empty file must never silence the notification. That
/// includes a file the decoder panics on, such as a WAV with sample rate 0.
fn select_playback(sound: NotificationSound, file: Option<&Path>) -> Playback {
    if let Some(path) = file {
        match decode_capped(|| open_sound_file(path)) {
            Ok(source) => return Playback::File(source),
            Err(error) => tracing::warn!(
                source = "notification_sound",
                path = %path.display(),
                %error,
                "Sound file unavailable, playing the built-in tone"
            ),
        }
    }
    Playback::Tones(sound_sequence(sound))
}

// ---------------------------------------------------------------------------
// Output device enumeration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AudioOutputDevice {
    pub name: String,
    pub is_default: bool,
}

pub(crate) fn list_output_devices() -> Result<Vec<AudioOutputDevice>, String> {
    let host = rodio::cpal::default_host();
    let default_name: Option<String> = host
        .default_output_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));

    host.output_devices()
        .map(|devices| {
            devices
                .filter_map(|d| {
                    let name = d.description().ok()?.name().to_string();
                    Some(AudioOutputDevice {
                        is_default: default_name.as_deref() == Some(name.as_str()),
                        name,
                    })
                })
                .collect()
        })
        .map_err(|_| "Audio output device enumeration unavailable".to_string())
}

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

pub(crate) use tuic_core::audio_output::resolve_output_stream;

/// Queue a built-in tone sequence at the given volume.
fn append_tones(player: &Player, seq: &SoundSequence, volume: f32, turn: Turn) {
    let volume = volume * seq.gain;
    for (i, note) in seq.notes.iter().enumerate() {
        let tone = EnvelopedTone::new(note.frequency, note.duration, volume, note.waveform);
        player.append(UntilNextSound::new(tone, turn, NEXT_SOUND_FADE));
        // Insert silence gap between notes (not after the last one)
        if i < seq.notes.len() - 1 && !seq.gap.is_zero() {
            player.append(
                rodio::source::Zero::new(
                    NonZero::new(1).expect("one channel is non-zero"),
                    NonZero::new(SAMPLE_RATE).expect("sample rate is non-zero"),
                )
                .take_duration(seq.gap),
            );
        }
    }
}

/// Play a notification sound on a background thread.
///
/// Volume is 0.0-1.0. `device_name` selects a specific output device;
/// `None` uses the system default. `file` is the user's sound file for this
/// type; `None` plays the built-in tone. Returns immediately; audio plays
/// asynchronously on a short-lived thread. A sound that is still playing ends
/// once this one is ready to play, not before.
pub(crate) fn play(
    sound: NotificationSound,
    volume: f32,
    device_name: Option<String>,
    file: Option<String>,
) {
    let volume = volume.clamp(0.0, 1.0);
    // Reserved here, not on the thread: the order of the calls decides which
    // sound is the newest, however long each one takes to get ready.
    let turn = Turn::reserve(&REQUESTED_SOUND, &PLAYING_SOUND);
    std::thread::spawn(move || {
        // Decoding and opening the device can fail or take time, so both
        // happen before this sound ends the one still playing.
        let playback = select_playback(sound, file.as_deref().map(Path::new));
        let Some(stream) = resolve_output_stream(device_name.as_deref()) else {
            tracing::warn!(source = "notification_sound", "Failed to open audio output");
            return;
        };
        let player = Player::connect_new(stream.mixer());
        if !turn.start() {
            // A sound requested later already plays.
            return;
        }

        match playback {
            Playback::File(source) => player.append(UntilNextSound::new(
                source.amplify(volume),
                turn,
                NEXT_SOUND_FADE,
            )),
            Playback::Tones(seq) => append_tones(&player, &seq, volume, turn),
        }

        // The audible source ends at exactly zero, then the stream remains open
        // through several device buffers. Dropping it immediately after the last
        // tone caused a relay-like crackle on macOS audio outputs.
        player.append(
            rodio::source::Zero::new(
                NonZero::new(1).expect("one channel is non-zero"),
                NonZero::new(SAMPLE_RATE).expect("sample rate is non-zero"),
            )
            .take_duration(OUTPUT_SETTLE_DURATION),
        );

        player.sleep_until_end();
    });
}

/// Tauri command: play a notification sound. The Settings Test button and real
/// notifications both arrive here with the same arguments.
#[tauri::command]
pub(crate) fn play_notification_sound(
    sound: NotificationSound,
    volume: f32,
    device: Option<String>,
    file: Option<String>,
) {
    play(sound, volume, device, file);
}

/// Tauri command: list available audio output devices. Shared by
/// `GET /audio/output-devices`.
#[tauri::command]
pub(crate) async fn list_audio_output_devices() -> Result<Vec<AudioOutputDevice>, String> {
    crate::audio_enumeration::run_bounded(
        "listing audio output devices",
        crate::audio_enumeration::ENUMERATION_TIMEOUT,
        list_output_devices,
    )
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_sound_types_produce_sequences() {
        let types = [
            NotificationSound::Question,
            NotificationSound::Completion,
            NotificationSound::Error,
            NotificationSound::Warning,
            NotificationSound::Info,
            NotificationSound::Attention,
        ];
        for sound in types {
            let seq = sound_sequence(sound);
            assert!(
                !seq.notes.is_empty(),
                "{sound:?} should have at least one note"
            );
            for note in &seq.notes {
                assert!(
                    note.frequency > 0.0,
                    "{sound:?} note frequency must be positive"
                );
                assert!(
                    !note.duration.is_zero(),
                    "{sound:?} note duration must be non-zero"
                );
            }
        }
    }

    #[test]
    fn envelope_attack_ramps_up() {
        let tone = EnvelopedTone::new(440.0, Duration::from_millis(100), 1.0, Waveform::Sine);
        // At sample 0, envelope should be 0
        assert!(tone.envelope().abs() < f32::EPSILON);
        // At half of attack (attack = 10ms = 480 samples at 48kHz)
        let mut tone = tone;
        tone.sample_index = 240;
        let env = tone.envelope();
        assert!(
            (env - 0.5).abs() < 0.01,
            "Expected ~0.5 at half-attack, got {env}"
        );
    }

    #[test]
    fn envelope_sustain_is_full() {
        let mut tone = EnvelopedTone::new(440.0, Duration::from_millis(100), 1.0, Waveform::Sine);
        // After attack ends (480 samples), envelope should be 1.0
        tone.sample_index = 500;
        assert!((tone.envelope() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn envelope_release_ramps_down() {
        let tone = EnvelopedTone::new(440.0, Duration::from_millis(100), 1.0, Waveform::Sine);
        let sustain_end = tone.sustain_end;
        let total = tone.total_samples;
        let release_mid = sustain_end + (total - sustain_end) / 2;

        let mut tone = tone;
        tone.sample_index = release_mid;
        let env = tone.envelope();
        assert!(
            (env - 0.5).abs() < 0.02,
            "Expected ~0.5 at mid-release, got {env}"
        );

        // The final emitted sample must be exactly silent. Merely approaching
        // zero still leaves a discontinuity when the source is detached.
        tone.sample_index = total - 1;
        let env = tone.envelope();
        assert!(
            env.abs() < f32::EPSILON,
            "Expected 0 at end of release, got {env}"
        );
    }

    #[test]
    fn source_produces_correct_sample_count() {
        let tone = EnvelopedTone::new(440.0, Duration::from_millis(100), 0.5, Waveform::Sine);
        let expected = tone.total_samples as usize;
        let count = tone.count(); // consumes iterator
        assert_eq!(count, expected);
    }

    #[test]
    fn triangle_waveform_range() {
        let tone = EnvelopedTone::new(440.0, Duration::from_millis(50), 1.0, Waveform::Triangle);
        // Collect all samples and verify they're in [-1, 1] (before volume scaling)
        for sample in tone {
            assert!(
                (-1.0..=1.0).contains(&sample),
                "Triangle sample out of range: {sample}"
            );
        }
    }

    #[test]
    fn sine_waveform_range() {
        let tone = EnvelopedTone::new(440.0, Duration::from_millis(50), 1.0, Waveform::Sine);
        for sample in tone {
            assert!(
                (-1.0..=1.0).contains(&sample),
                "Sine sample out of range: {sample}"
            );
        }
    }

    #[test]
    fn error_and_warning_use_triangle() {
        let error_seq = sound_sequence(NotificationSound::Error);
        let warning_seq = sound_sequence(NotificationSound::Warning);
        for note in &error_seq.notes {
            assert!(
                matches!(note.waveform, Waveform::Triangle),
                "Error notes should use triangle"
            );
        }
        for note in &warning_seq.notes {
            assert!(
                matches!(note.waveform, Waveform::Triangle),
                "Warning notes should use triangle"
            );
        }
    }

    /// The attention call is a deliberate two-knock-and-rise motif.
    #[test]
    fn attention_uses_the_approved_double_knock_motif() {
        let seq = sound_sequence(NotificationSound::Attention);
        assert_eq!(seq.notes.len(), 3);
        assert_eq!(seq.gap, Duration::from_millis(50));
        assert_eq!(
            seq.notes
                .iter()
                .map(|note| note.frequency as u32)
                .collect::<Vec<_>>(),
            vec![392, 392, 659]
        );
        assert_eq!(
            seq.notes
                .iter()
                .map(|note| note.duration)
                .collect::<Vec<_>>(),
            vec![
                Duration::from_millis(75),
                Duration::from_millis(75),
                Duration::from_millis(140),
            ]
        );
        for note in &seq.notes {
            assert!(matches!(note.waveform, Waveform::Triangle));
        }
    }

    /// The call is prominent but still below the ordinary chimes' full gain.
    #[test]
    fn attention_attenuates_itself_below_the_chimes() {
        let attention = sound_sequence(NotificationSound::Attention);
        assert!(
            attention.gain < 1.0,
            "attention call must stay below full gain"
        );
        for other in [
            NotificationSound::Question,
            NotificationSound::Completion,
            NotificationSound::Error,
            NotificationSound::Warning,
            NotificationSound::Info,
        ] {
            assert!(
                (sound_sequence(other).gain - 1.0).abs() < f32::EPSILON,
                "{other:?} plays at the user's configured volume"
            );
        }
    }

    /// Mono 16-bit PCM WAV with `seconds` of a quiet square wave.
    fn wav_bytes(sample_rate: u32, seconds: f32) -> Vec<u8> {
        let frames = (sample_rate as f32 * seconds) as u32;
        let data_len = frames * 2;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let value: i16 = if (i / 20) % 2 == 0 { 3000 } else { -3000 };
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    fn write_file(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/fixtures/notification_sound")
            .join(name)
    }

    // Catches: a missing, unreadable or non-audio file silencing the
    // notification instead of falling back to the built-in tone.
    #[test]
    fn unreadable_sound_files_fall_back_to_the_built_in_tone() {
        let dir = tempfile::TempDir::new().unwrap();
        let garbage = write_file(&dir, "garbage.wav", b"this is not audio at all");
        let empty = write_file(&dir, "empty.ogg", b"");
        let missing = dir.path().join("moved-away.wav");
        for path in [
            garbage.as_path(),
            empty.as_path(),
            missing.as_path(),
            dir.path(),
        ] {
            match select_playback(NotificationSound::Question, Some(path)) {
                Playback::Tones(seq) => assert_eq!(
                    seq.notes.len(),
                    sound_sequence(NotificationSound::Question).notes.len(),
                    "{path:?} must play the question tone"
                ),
                Playback::File(_) => panic!("{path:?} must not be played as a file"),
            }
        }
    }

    // Catches: a WAV whose header is valid but whose audio is missing (for
    // example cut off while copying) playing silence instead of the tone.
    #[test]
    fn files_without_audio_fall_back_to_the_built_in_tone() {
        let dir = tempfile::TempDir::new().unwrap();
        let header_only = wav_bytes(8_000, 0.0);
        let mut cut_off = wav_bytes(8_000, 1.0);
        cut_off.truncate(44);
        for (name, bytes) in [("header-only.wav", header_only), ("cut-off.wav", cut_off)] {
            let path = write_file(&dir, name, &bytes);
            assert!(
                matches!(
                    select_playback(NotificationSound::Question, Some(&path)),
                    Playback::Tones(_)
                ),
                "{name} has no audio and must play the tone"
            );
        }
    }

    // Catches: a decoder panic ending the playback thread, so that neither the
    // file nor the tone plays.
    #[test]
    fn a_file_the_decoder_panics_on_falls_back_to_the_built_in_tone() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut bytes = wav_bytes(8_000, 0.1);
        bytes[24..28].copy_from_slice(&0u32.to_le_bytes()); // sample rate
        let path = write_file(&dir, "rate-zero.wav", &bytes);
        assert!(matches!(
            select_playback(NotificationSound::Question, Some(&path)),
            Playback::Tones(_)
        ));
    }

    /// Reserve the next turn and start it at once, as a sound that is ready.
    fn started(requested: &'static AtomicU64, playing: &'static AtomicU64) -> Turn {
        let turn = Turn::reserve(requested, playing);
        assert!(turn.start(), "the newest request starts");
        turn
    }

    // Catches: two sounds playing on top of each other when the second starts
    // before the first has ended, or the first ending with a click.
    #[test]
    fn a_new_sound_fades_out_the_one_still_playing() {
        static REQUESTED: AtomicU64 = AtomicU64::new(0);
        static PLAYING: AtomicU64 = AtomicU64::new(0);
        let fade = Duration::from_millis(20);
        let sine = || rodio::source::SineWave::new(440.0);
        let mut first = UntilNextSound::new(sine(), started(&REQUESTED, &PLAYING), fade);
        let before: Vec<f32> = first.by_ref().take(4_800).collect();
        let reference: Vec<f32> = sine().take(4_800).collect();
        assert_eq!(before, reference, "unchanged while it is the newest");

        let second = UntilNextSound::new(sine(), started(&REQUESTED, &PLAYING), fade);
        // Bounded, so a source that never ends fails instead of hanging.
        let rest: Vec<f32> = first.take(48_000).collect();
        // 20 ms at 48 kHz, one channel.
        assert!(rest.len().abs_diff(960) <= 1, "{} samples", rest.len());
        for sample in &rest[rest.len() - 10..] {
            assert!(sample.abs() < 0.02, "end sample {sample} not faded");
        }
        let after: Vec<f32> = second.take(4_800).collect();
        assert_eq!(after, reference, "the newest sound plays unchanged");
    }

    // Catches: the remaining notes of a tone sequence playing under the new sound.
    #[test]
    fn notes_that_have_not_started_are_dropped_by_a_new_sound() {
        static REQUESTED: AtomicU64 = AtomicU64::new(0);
        static PLAYING: AtomicU64 = AtomicU64::new(0);
        let waiting = UntilNextSound::new(
            rodio::source::SineWave::new(440.0),
            started(&REQUESTED, &PLAYING),
            Duration::from_millis(20),
        );
        started(&REQUESTED, &PLAYING);
        assert_eq!(waiting.take(48_000).count(), 0);
    }

    // Catches: a replacement whose file or output device fails cutting the
    // sound that plays, so that nothing is heard at all.
    #[test]
    fn a_replacement_that_never_gets_ready_leaves_the_current_sound_playing() {
        static REQUESTED: AtomicU64 = AtomicU64::new(0);
        static PLAYING: AtomicU64 = AtomicU64::new(0);
        let sine = || rodio::source::SineWave::new(440.0);
        let current = UntilNextSound::new(
            sine(),
            started(&REQUESTED, &PLAYING),
            Duration::from_millis(20),
        );
        // Requested, but its device failed: it never starts.
        Turn::reserve(&REQUESTED, &PLAYING);
        let played: Vec<f32> = current.take(48_000).collect();
        let reference: Vec<f32> = sine().take(48_000).collect();
        assert_eq!(played, reference, "the current sound plays on unchanged");
    }

    // Catches: a sound that took longer to get ready playing over, or ending,
    // a sound that was requested after it and already plays.
    #[test]
    fn a_sound_requested_earlier_does_not_play_once_a_later_one_started() {
        static REQUESTED: AtomicU64 = AtomicU64::new(0);
        static PLAYING: AtomicU64 = AtomicU64::new(0);
        let slow = Turn::reserve(&REQUESTED, &PLAYING);
        let fast = started(&REQUESTED, &PLAYING);
        assert!(!slow.start(), "the older request is out of date");
        assert!(!fast.is_over(), "the newer sound keeps playing");
    }

    /// A mono 48 kHz source that panics after `left` samples, like a decoder
    /// that fails in the middle of a file.
    struct PanicsAfter {
        left: usize,
    }

    impl Iterator for PanicsAfter {
        type Item = rodio::Sample;

        fn next(&mut self) -> Option<rodio::Sample> {
            assert!(self.left > 0, "decoder failed in the middle of the file");
            self.left -= 1;
            Some(0.25)
        }
    }

    impl Source for PanicsAfter {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> rodio::ChannelCount {
            NonZero::new(1).expect("one channel is non-zero")
        }

        fn sample_rate(&self) -> rodio::SampleRate {
            NonZero::new(48_000).expect("sample rate is non-zero")
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    // Catches: a decoder that fails after the header passing the check and then
    // ending the sound early on the mixer, instead of playing the tone.
    #[test]
    fn a_decoder_failing_late_falls_back_before_playback() {
        let one_second = 48_000;
        assert!(decode_capped(|| Ok(PanicsAfter { left: one_second })).is_err());
    }

    // Catches: decoding a long file to its end although only the first seconds
    // play, which would make the file work unbounded.
    #[test]
    fn decoding_stops_at_the_cap() {
        let ten_seconds = 480_000;
        let audio = decode_capped(|| Ok(PanicsAfter { left: ten_seconds }))
            .expect("only the part that plays is decoded");
        let limit = (MAX_SOUND_FILE_DURATION.as_secs_f64() * 48_000.0) as usize;
        let played = audio.count();
        assert!(played.abs_diff(limit) <= 1, "decoded {played} samples");
    }

    /// Endless silence in any format, like a decoder whose header claims it.
    struct Silence {
        channels: u16,
        sample_rate: u32,
    }

    impl Iterator for Silence {
        type Item = rodio::Sample;

        fn next(&mut self) -> Option<rodio::Sample> {
            Some(0.0)
        }
    }

    impl Source for Silence {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> rodio::ChannelCount {
            NonZero::new(self.channels).expect("test uses channels > 0")
        }

        fn sample_rate(&self) -> rodio::SampleRate {
            NonZero::new(self.sample_rate).expect("test uses a rate > 0")
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    // Catches: a header that claims a huge sample rate and many channels
    // filling memory with the 4 seconds that play, instead of the tone.
    #[test]
    fn a_file_claiming_too_much_audio_falls_back_before_playback() {
        let error = decode_capped(|| {
            Ok(Silence {
                channels: 255,
                sample_rate: 4_000_000,
            })
        })
        .err();
        assert_eq!(error.as_deref(), Some("too much audio for a notification"));
    }

    // Catches: the memory bound rejecting a file in an ordinary high format.
    #[test]
    fn a_file_at_192_khz_with_8_channels_still_plays() {
        let audio = decode_capped(|| {
            Ok(Silence {
                channels: 8,
                sample_rate: 192_000,
            })
        })
        .expect("8 channels at 192 kHz fit the bound");
        assert_eq!(audio.channels().get(), 8);
    }

    // Catches: a FIFO that replaces the file after the check on the path
    // blocking the playback thread in `open`, instead of being refused.
    #[cfg(unix)]
    #[test]
    fn a_fifo_swapped_in_after_the_path_check_is_refused_without_blocking() {
        let dir = tempfile::TempDir::new().unwrap();
        let fifo = dir.path().join("swapped.fifo");
        let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(open_regular_file(&fifo).err());
        });
        let error = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("opening the FIFO blocked");
        assert_eq!(error.as_deref(), Some("not a regular file"));
    }

    #[test]
    fn a_regular_file_opens_and_reads() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = write_file(&dir, "chime.wav", &wav_bytes(8_000, 0.1));
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut open_regular_file(&path).unwrap(), &mut bytes).unwrap();
        assert_eq!(bytes, wav_bytes(8_000, 0.1));
    }

    // Catches: a FIFO blocking the playback thread in `open` forever, or a
    // device such as /dev/zero being decoded without end.
    #[cfg(unix)]
    #[test]
    fn special_files_fall_back_to_the_built_in_tone() {
        let dir = tempfile::TempDir::new().unwrap();
        let fifo = dir.path().join("sound.fifo");
        let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        for path in [fifo, std::path::PathBuf::from("/dev/zero")] {
            let (tx, rx) = std::sync::mpsc::channel();
            let probe = path.clone();
            std::thread::spawn(move || {
                let tones = matches!(
                    select_playback(NotificationSound::Info, Some(&probe)),
                    Playback::Tones(_)
                );
                let _ = tx.send(tones);
            });
            let tones = rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("{path:?} blocked the playback thread"));
            assert!(tones, "{path:?} must play the tone");
        }
    }

    #[test]
    fn no_sound_file_plays_the_built_in_tone() {
        assert!(matches!(
            select_playback(NotificationSound::Attention, None),
            Playback::Tones(_)
        ));
    }

    // Catches: the wav/vorbis decoder features being dropped from Cargo.toml,
    // which would turn every configured file into the fallback tone.
    #[test]
    fn wav_and_ogg_vorbis_files_play_as_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let wav = write_file(&dir, "chime.wav", &wav_bytes(8_000, 0.25));
        for path in [wav, fixture("chime.ogg")] {
            let Playback::File(source) =
                select_playback(NotificationSound::Completion, Some(&path))
            else {
                panic!("{path:?} must decode");
            };
            let samples = source.count();
            assert!(samples > 0, "{path:?} produced no samples");
        }
    }

    // Catches: a long file playing to its end instead of stopping at the cap.
    #[test]
    fn long_sound_files_stop_at_the_duration_limit() {
        let dir = tempfile::TempDir::new().unwrap();
        let rate = 8_000;
        let long = write_file(&dir, "long.wav", &wav_bytes(rate, 10.0));
        let Playback::File(source) = select_playback(NotificationSound::Info, Some(&long)) else {
            panic!("long.wav must decode");
        };
        let length = source
            .total_duration()
            .expect("a decoded file has a length");
        let one_frame = Duration::from_secs_f64(1.0 / f64::from(rate));
        assert!(
            length.abs_diff(MAX_SOUND_FILE_DURATION) <= one_frame,
            "length {length:?}"
        );
        let channels = usize::from(source.channels().get());
        let played = source.count() / channels;
        let limit = (MAX_SOUND_FILE_DURATION.as_secs_f64() * f64::from(rate)) as usize;
        assert!(
            played.abs_diff(limit) <= 1,
            "played {played} frames, limit is {limit}"
        );
    }

    // Catches: the cut at the limit ending on a full-scale sample (an audible
    // click) or the fade reaching back into the start of the sound.
    #[test]
    fn capped_source_fades_out_only_before_the_cut() {
        let limit = Duration::from_millis(500);
        let fade = Duration::from_millis(100);
        let samples: Vec<f32> =
            CappedSource::new(rodio::source::SineWave::new(440.0), limit, fade).collect();
        assert!(
            samples.len().abs_diff(24_000) <= 1,
            "{} samples",
            samples.len()
        );
        let reference: Vec<f32> = rodio::source::SineWave::new(440.0)
            .take(samples.len())
            .collect();
        // Before the fade window the sound is untouched.
        let fade_start = 24_000 - 4_800;
        for i in (0..fade_start - 1).step_by(997) {
            assert!(
                (samples[i] - reference[i]).abs() < 1e-6,
                "sample {i} changed"
            );
        }
        // The last samples are close to silence.
        for sample in &samples[samples.len() - 10..] {
            assert!(sample.abs() < 0.01, "tail sample {sample} not faded");
        }
    }

    // Catches: a file that ends on its own just before the limit losing level
    // in its last moments, as if it had been cut.
    #[test]
    fn files_ending_just_before_the_limit_are_not_faded() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = write_file(&dir, "almost.wav", &wav_bytes(8_000, 3.9));
        let Playback::File(source) = select_playback(NotificationSound::Question, Some(&path))
        else {
            panic!("almost.wav must decode");
        };
        let original: Vec<f32> = open_sound_file(&path).unwrap().collect();
        let played: Vec<f32> = source.collect();
        assert_eq!(played, original, "a 3.9 s file is neither cut nor faded");
    }

    // Catches: the same, for a source that reports no length (the decision
    // must come from the audio, not from metadata).
    #[test]
    fn sources_without_a_length_are_not_faded_when_they_end_first() {
        let ends_first =
            rodio::source::SineWave::new(440.0).take_duration(Duration::from_millis(450));
        assert_eq!(ends_first.total_duration(), None);
        let played: Vec<f32> = CappedSource::new(
            ends_first,
            Duration::from_millis(500),
            Duration::from_millis(100),
        )
        .collect();
        let reference: Vec<f32> = rodio::source::SineWave::new(440.0)
            .take_duration(Duration::from_millis(450))
            .collect();
        assert_eq!(played, reference);
    }

    // Catches: the cap or its fade touching a file that is shorter than the limit.
    #[test]
    fn short_files_keep_their_own_length() {
        let dir = tempfile::TempDir::new().unwrap();
        let short = write_file(&dir, "short.wav", &wav_bytes(8_000, 0.1));
        let Playback::File(source) = select_playback(NotificationSound::Error, Some(&short)) else {
            panic!("short.wav must decode");
        };
        assert_eq!(source.total_duration(), Some(Duration::from_millis(100)));
        let original: Vec<f32> = open_sound_file(&short).unwrap().collect();
        let played: Vec<f32> = source.collect();
        assert_eq!(played, original, "a short file is neither cut nor faded");
    }

    #[test]
    fn question_completion_info_use_sine() {
        let types = [
            NotificationSound::Question,
            NotificationSound::Completion,
            NotificationSound::Info,
        ];
        for sound in types {
            let seq = sound_sequence(sound);
            for note in &seq.notes {
                assert!(
                    matches!(note.waveform, Waveform::Sine),
                    "{sound:?} should use sine"
                );
            }
        }
    }
}
