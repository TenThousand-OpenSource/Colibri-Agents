//! Native audio playback, pure-Rust WAV tone/chime synthesis, macOS TTS (`say`),
//! and non-blocking IDE sound notifications.

use colibri_ide_core::LogStore;
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundEvent {
    AgentDone,
    ApprovalNeeded,
    Error,
    Ping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waveform {
    Sine,
    Square,
    Triangle,
}

impl Waveform {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "square" => Self::Square,
            "triangle" | "tri" => Self::Triangle,
            _ => Self::Sine,
        }
    }
}

#[derive(Clone)]
pub struct AudioEngine {
    enabled: Arc<AtomicBool>,
    /// Stored as `volume * 100.0` (0..=100).
    volume_pct: Arc<AtomicU32>,
    logs: LogStore,
}

impl AudioEngine {
    pub fn new(logs: LogStore) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(true)),
            volume_pct: Arc::new(AtomicU32::new(75)),
            logs,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        (self.volume_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0
    }

    pub fn set_volume(&self, vol: f32) {
        let pct = (vol.clamp(0.0, 1.0) * 100.0).round() as u32;
        self.volume_pct.store(pct, Ordering::Relaxed);
    }

    /// Fires a non-blocking synthesized notification chime on the provided Tokio runtime.
    pub fn notify_async(&self, rt: &tokio::runtime::Handle, event: SoundEvent) {
        if !self.is_enabled() {
            return;
        }
        let engine = self.clone();
        rt.spawn(async move {
            let _ = engine.play_event_chime(event).await;
        });
    }

    /// Synthesizes and plays an event chime (`AgentDone`, `ApprovalNeeded`, `Error`, `Ping`).
    pub async fn play_event_chime(&self, event: SoundEvent) -> Result<String, String> {
        let notes: &[(f32, u32)] = match event {
            SoundEvent::AgentDone => &[(523.25, 110), (659.25, 110), (783.99, 180)],
            SoundEvent::ApprovalNeeded => &[(587.33, 120), (880.0, 180)],
            SoundEvent::Error => &[(311.13, 150), (233.08, 220)],
            SoundEvent::Ping => &[(740.0, 90)],
        };
        let wav = synthesize_sequence_wav(notes, Waveform::Sine, self.volume());
        self.play_wav_bytes(&wav, &format!("chime-{event:?}")).await
    }

    /// Synthesizes a custom tone (sine/square/triangle) and plays it via the OS audio player.
    pub async fn play_tone(
        &self,
        freq_hz: f32,
        duration_ms: u32,
        waveform: Waveform,
        volume: Option<f32>,
    ) -> Result<String, String> {
        let freq = freq_hz.clamp(40.0, 16_000.0);
        let dur = duration_ms.clamp(20, 8_000);
        let vol = volume.unwrap_or_else(|| self.volume()).clamp(0.0, 1.0);
        let wav = synthesize_sequence_wav(&[(freq, dur)], waveform, vol);
        self.play_wav_bytes(&wav, "tone").await
    }

    /// Plays a local audio file (`.wav`, `.mp3`, `.aiff`, `.m4a`, `.ogg`, `.flac`).
    pub async fn play_file(&self, path: &Path, volume: Option<f32>) -> Result<String, String> {
        if !path.is_file() {
            return Err(format!("Audio file not found: {}", path.display()));
        }
        let vol = volume.unwrap_or_else(|| self.volume()).clamp(0.0, 1.0);
        #[cfg(target_os = "macos")]
        let output = Command::new("/usr/bin/afplay")
            .arg("-v")
            .arg(format!("{vol:.2}"))
            .arg(path)
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| format!("afplay failed: {e}"))?;

        #[cfg(not(target_os = "macos"))]
        let output = Command::new("aplay")
            .arg(path)
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| format!("aplay failed: {e}"))?;

        if output.status.success() {
            let msg = format!("Played audio file {} (vol {:.0}%)", path.display(), vol * 100.0);
            self.logs.info("audio", &msg);
            Ok(msg)
        } else {
            Err(format!("Audio playback exited with {}", output.status))
        }
    }

    /// Speaks text aloud using native macOS TTS (`say`).
    pub async fn speak_text(
        &self,
        text: &str,
        voice: Option<&str>,
        rate_wpm: Option<u32>,
    ) -> Result<String, String> {
        let clean = text.trim();
        if clean.is_empty() {
            return Err("Empty text for TTS".to_string());
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = Command::new("/usr/bin/say");
            if let Some(v) = voice.filter(|s| !s.trim().is_empty()) {
                cmd.arg("-v").arg(v.trim());
            }
            if let Some(r) = rate_wpm {
                cmd.arg("-r").arg(r.clamp(80, 420).to_string());
            }
            cmd.arg(clean).kill_on_drop(true);
            let out = cmd.output().await.map_err(|e| format!("say failed: {e}"))?;
            if out.status.success() {
                let msg = format!("Spoke {} chars via macOS TTS", clean.len());
                self.logs.info("audio", &msg);
                Ok(msg)
            } else {
                Err(format!("TTS failed: {}", String::from_utf8_lossy(&out.stderr)))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (voice, rate_wpm);
            Err("Native TTS is currently implemented for macOS".to_string())
        }
    }

    async fn play_wav_bytes(&self, wav: &[u8], tag: &str) -> Result<String, String> {
        let tmp: PathBuf = std::env::temp_dir().join(format!(
            "colibri-audio-{tag}-{}.wav",
            uuid::Uuid::new_v4().simple()
        ));
        tokio::fs::write(&tmp, wav)
            .await
            .map_err(|e| format!("Failed writing temp WAV: {e}"))?;
        let res = self.play_file(&tmp, Some(1.0)).await;
        let _ = tokio::fs::remove_file(&tmp).await;
        res
    }
}

/// Pure-Rust 16-bit mono 44.1kHz PCM WAV synthesizer with attack/release fade envelope.
pub fn synthesize_sequence_wav(notes: &[(f32, u32)], waveform: Waveform, volume: f32) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    let vol = volume.clamp(0.0, 1.0);
    let mut samples: Vec<i16> = Vec::new();

    for &(freq, dur_ms) in notes {
        let count = ((SAMPLE_RATE as u64 * u64::from(dur_ms)) / 1000).max(1) as usize;
        let fade = (count / 10).clamp(1, 440);
        for i in 0..count {
            let t = (i as f32) / (SAMPLE_RATE as f32);
            let phase = (t * freq) % 1.0;
            let raw = match waveform {
                Waveform::Sine => (TAU * phase).sin(),
                Waveform::Square => if phase < 0.5 { 0.7 } else { -0.7 },
                Waveform::Triangle => 4.0 * (phase - 0.5).abs() - 1.0,
            };
            let env = if i < fade {
                i as f32 / fade as f32
            } else if i + fade > count {
                (count - i) as f32 / fade as f32
            } else {
                1.0
            };
            let s = (raw * env * vol * 24_000.0).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            samples.push(s);
        }
    }

    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}
