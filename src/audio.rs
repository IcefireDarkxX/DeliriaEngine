use std::{
    cmp::Ordering,
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use glam::{Quat, Vec3};
use kira::{
    AudioManager, AudioManagerSettings, DefaultBackend, Mix, Tween,
    clock::{ClockHandle, ClockSpeed, ClockTime},
    effect::{
        delay::DelayBuilder,
        filter::{FilterBuilder, FilterMode},
        reverb::ReverbBuilder,
    },
    listener::ListenerHandle,
    sound::{static_sound::StaticSoundData, streaming::StreamingSoundData},
    track::{SpatialTrackBuilder, SpatialTrackHandle, TrackBuilder, TrackHandle},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetKind {
    Buffered,
    Streamed,
}

#[derive(Debug)]
struct AssetEntry {
    path: PathBuf,
    kind: AssetKind,
}

#[derive(Default)]
struct SoundAssets {
    entries: HashMap<String, AssetEntry>,
    buffered: HashMap<PathBuf, StaticSoundData>,
}

impl SoundAssets {
    fn load_buffered(&mut self, name: String, path: &Path) -> Result<()> {
        validate_name(&name, "sound")?;
        let path = canonical_audio_path(path)?;
        if !self.buffered.contains_key(&path) {
            let data = StaticSoundData::from_file(&path)
                .with_context(|| format!("failed to decode audio file {}", path.display()))?;
            self.buffered.insert(path.clone(), data);
        }
        self.insert_entry(name, path, AssetKind::Buffered);
        Ok(())
    }

    fn load_streamed(&mut self, name: String, path: &Path) -> Result<()> {
        validate_name(&name, "sound")?;
        let path = canonical_audio_path(path)?;
        StreamingSoundData::from_file(&path)
            .with_context(|| format!("failed to open streaming audio file {}", path.display()))?;
        self.insert_entry(name, path, AssetKind::Streamed);
        Ok(())
    }

    fn insert_entry(&mut self, name: String, path: PathBuf, kind: AssetKind) {
        let previous = self.entries.insert(name, AssetEntry { path, kind });
        if let Some(previous) = previous {
            self.evict_if_unreferenced(&previous.path);
        }
    }

    fn reload(&mut self, name: &str) -> Result<()> {
        let entry = self
            .entries
            .get(name)
            .with_context(|| format!("sound '{name}' is not loaded"))?;
        let path = entry.path.clone();
        let kind = entry.kind;
        if kind == AssetKind::Buffered {
            let data = StaticSoundData::from_file(&path)
                .with_context(|| format!("failed to reload audio file {}", path.display()))?;
            self.buffered.insert(path, data);
        } else {
            StreamingSoundData::from_file(&path)
                .with_context(|| format!("failed to reload streaming audio {}", path.display()))?;
        }
        Ok(())
    }

    fn unload(&mut self, name: &str) -> Result<()> {
        let entry = self
            .entries
            .remove(name)
            .with_context(|| format!("sound '{name}' is not loaded"))?;
        self.evict_if_unreferenced(&entry.path);
        Ok(())
    }

    fn evict_if_unreferenced(&mut self, path: &Path) {
        if !self.entries.values().any(|entry| entry.path == path) {
            self.buffered.remove(path);
        }
    }

    fn buffered(&self, name: &str) -> Result<StaticSoundData> {
        let entry = self
            .entries
            .get(name)
            .with_context(|| format!("sound '{name}' is not loaded"))?;
        self.buffered
            .get(&entry.path)
            .cloned()
            .with_context(|| format!("buffered asset '{name}' is missing from the cache"))
    }

    fn streaming_path(&self, name: &str) -> Result<PathBuf> {
        let entry = self
            .entries
            .get(name)
            .with_context(|| format!("sound '{name}' is not loaded"))?;
        Ok(entry.path.clone())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn buffered_len(&self) -> usize {
        self.buffered.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BusEffect {
    None,
    Reverb,
    Delay,
    LowPass,
}

impl BusEffect {
    pub(crate) fn parse(name: &str) -> Result<Self> {
        match name {
            "none" => Ok(Self::None),
            "reverb" => Ok(Self::Reverb),
            "delay" => Ok(Self::Delay),
            "low_pass" => Ok(Self::LowPass),
            _ => bail!("audio effect must be 'none', 'reverb', 'delay', or 'low_pass'"),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum AudioCommand {
    LoadSound {
        name: String,
        path: String,
    },
    LoadStreamingSound {
        name: String,
        path: String,
    },
    ReloadSound {
        name: String,
    },
    UnloadSound {
        name: String,
    },
    CreateBus {
        name: String,
        volume_db: f32,
        effect: BusEffect,
        effect_amount: f32,
    },
    SetBusVolume {
        name: String,
        volume_db: f32,
    },
    PauseBus {
        name: String,
    },
    ResumeBus {
        name: String,
    },
    PlaySound {
        name: String,
        bus: Option<String>,
    },
    PlayStreaming {
        name: String,
        bus: String,
    },
    PlaySequence {
        bus: String,
        bpm: f64,
        events: Vec<SequenceEvent>,
    },
    CreateEmitter {
        id: u32,
        position: Vec3,
    },
    SetEmitterPosition {
        id: u32,
        position: Vec3,
    },
    PlaySpatialSound {
        id: u32,
        name: String,
    },
    SetListenerTransform {
        position: Vec3,
        rotation: Quat,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SequenceEvent {
    pub sound: String,
    pub beat: u64,
}

pub struct AudioSystem {
    manager: AudioManager<DefaultBackend>,
    listener: ListenerHandle,
    assets: SoundAssets,
    buses: HashMap<String, TrackHandle>,
    emitters: HashMap<u32, SpatialTrackHandle>,
    sequence_clocks: Vec<(ClockHandle, ClockTime)>,
}

impl AudioSystem {
    pub fn new() -> Result<Self> {
        let mut manager = AudioManager::<DefaultBackend>::new(AudioManagerSettings::default())
            .map_err(|error| {
                anyhow::anyhow!("failed to initialize Kira audio output: {error:?}")
            })?;
        let listener = manager
            .add_listener(Vec3::ZERO, Quat::IDENTITY)
            .map_err(|error| anyhow::anyhow!("failed to create audio listener: {error:?}"))?;

        Ok(Self {
            manager,
            listener,
            assets: SoundAssets::default(),
            buses: HashMap::new(),
            emitters: HashMap::new(),
            sequence_clocks: Vec::new(),
        })
    }

    pub(crate) fn apply_commands(&mut self, commands: Vec<AudioCommand>) -> Result<()> {
        self.sequence_clocks.retain(|(clock, end_time)| {
            clock.time().partial_cmp(end_time) != Some(Ordering::Greater)
        });
        for command in commands {
            match command {
                AudioCommand::LoadSound { name, path } => self.load_sound(name, path)?,
                AudioCommand::LoadStreamingSound { name, path } => {
                    self.load_streaming_sound(name, path)?
                }
                AudioCommand::ReloadSound { name } => self.assets.reload(&name)?,
                AudioCommand::UnloadSound { name } => self.assets.unload(&name)?,
                AudioCommand::CreateBus {
                    name,
                    volume_db,
                    effect,
                    effect_amount,
                } => self.create_bus(name, volume_db, effect, effect_amount)?,
                AudioCommand::SetBusVolume { name, volume_db } => {
                    self.set_bus_volume(&name, volume_db)?
                }
                AudioCommand::PauseBus { name } => self.bus_mut(&name)?.pause(Tween::default()),
                AudioCommand::ResumeBus { name } => self.bus_mut(&name)?.resume(Tween::default()),
                AudioCommand::PlaySound { name, bus } => {
                    if let Some(bus) = bus {
                        self.play_sound_on_bus(&name, &bus)?;
                    } else {
                        self.play_sound(&name)?;
                    }
                }
                AudioCommand::PlayStreaming { name, bus } => {
                    self.play_streaming_on_bus(&name, &bus)?
                }
                AudioCommand::PlaySequence { bus, bpm, events } => {
                    self.play_sequence(&bus, bpm, &events)?
                }
                AudioCommand::CreateEmitter { id, position } => {
                    self.create_emitter(id, position)?
                }
                AudioCommand::SetEmitterPosition { id, position } => {
                    self.set_emitter_position(id, position)?
                }
                AudioCommand::PlaySpatialSound { id, name } => {
                    self.play_spatial_sound(id, &name)?
                }
                AudioCommand::SetListenerTransform { position, rotation } => {
                    self.set_listener_transform(position, rotation)?
                }
            }
        }
        Ok(())
    }

    pub fn load_sound(&mut self, name: impl Into<String>, path: impl AsRef<Path>) -> Result<()> {
        self.assets.load_buffered(name.into(), path.as_ref())
    }

    pub fn load_streaming_sound(
        &mut self,
        name: impl Into<String>,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        self.assets.load_streamed(name.into(), path.as_ref())
    }

    pub fn reload_sound(&mut self, name: &str) -> Result<()> {
        self.assets.reload(name)
    }

    pub fn unload_sound(&mut self, name: &str) -> Result<()> {
        self.assets.unload(name)
    }

    pub(crate) fn create_bus(
        &mut self,
        name: impl Into<String>,
        volume_db: f32,
        effect: BusEffect,
        effect_amount: f32,
    ) -> Result<()> {
        let name = name.into();
        validate_name(&name, "bus")?;
        validate_volume(volume_db)?;
        validate_effect_amount(effect, effect_amount)?;
        if self.buses.contains_key(&name) {
            bail!("audio bus '{name}' already exists");
        }

        let mut builder = TrackBuilder::new().volume(volume_db);
        builder = match effect {
            BusEffect::None => builder,
            BusEffect::Reverb => builder.with_effect(
                ReverbBuilder::new().feedback(f64::from(effect_amount.clamp(0.0, 0.95))),
            ),
            BusEffect::Delay => builder.with_effect(
                DelayBuilder::new()
                    .delay_time(Duration::from_secs_f32(effect_amount.clamp(0.01, 2.0)))
                    .mix(Mix(0.3)),
            ),
            BusEffect::LowPass => builder.with_effect(
                FilterBuilder::new()
                    .mode(FilterMode::LowPass)
                    .cutoff(f64::from(effect_amount.clamp(20.0, 20_000.0))),
            ),
        };
        let track = self
            .manager
            .add_sub_track(builder)
            .map_err(|error| anyhow::anyhow!("failed to create audio bus '{name}': {error:?}"))?;
        self.buses.insert(name, track);
        Ok(())
    }

    pub fn set_bus_volume(&mut self, name: &str, volume_db: f32) -> Result<()> {
        validate_volume(volume_db)?;
        self.bus_mut(name)?.set_volume(volume_db, Tween::default());
        Ok(())
    }

    fn bus_mut(&mut self, name: &str) -> Result<&mut TrackHandle> {
        self.buses
            .get_mut(name)
            .with_context(|| format!("audio bus '{name}' does not exist"))
    }

    pub fn play_sound(&mut self, name: &str) -> Result<()> {
        let sound = self.assets.buffered(name)?;
        self.manager
            .play(sound)
            .map_err(|error| anyhow::anyhow!("failed to play sound '{name}': {error:?}"))?;
        Ok(())
    }

    pub fn play_sound_on_bus(&mut self, name: &str, bus: &str) -> Result<()> {
        let sound = self.assets.buffered(name)?;
        self.bus_mut(bus)?
            .play(sound)
            .map_err(|error| anyhow::anyhow!("failed to play sound '{name}': {error:?}"))?;
        Ok(())
    }

    pub fn play_streaming_on_bus(&mut self, name: &str, bus: &str) -> Result<()> {
        let path = self.assets.streaming_path(name)?;
        let stream = StreamingSoundData::from_file(&path)
            .with_context(|| format!("failed to open stream '{}'", path.display()))?;
        self.bus_mut(bus)?
            .play(stream)
            .map_err(|error| anyhow::anyhow!("failed to start stream '{name}': {error:?}"))?;
        Ok(())
    }

    pub(crate) fn play_sequence(
        &mut self,
        bus: &str,
        bpm: f64,
        events: &[SequenceEvent],
    ) -> Result<()> {
        validate_sequence(bpm, events, &self.assets)?;
        self.bus_mut(bus)?;

        let mut clock = self
            .manager
            .add_clock(ClockSpeed::TicksPerMinute(bpm))
            .map_err(|error| anyhow::anyhow!("failed to create sequence clock: {error:?}"))?;
        let start_time = clock.time();
        let last_beat = events
            .iter()
            .map(|event| event.beat)
            .max()
            .unwrap_or_default();
        for event in events {
            let when = start_time + event.beat;
            match self.assets.entries[&event.sound].kind {
                AssetKind::Buffered => {
                    let sound = self.assets.buffered(&event.sound)?.start_time(when);
                    self.bus_mut(bus)?
                        .play(sound)
                        .map_err(|error| anyhow::anyhow!("failed to schedule sound: {error:?}"))?;
                }
                AssetKind::Streamed => {
                    let path = self.assets.streaming_path(&event.sound)?;
                    let stream = StreamingSoundData::from_file(&path)
                        .with_context(|| format!("failed to open stream '{}'", path.display()))?
                        .start_time(when);
                    self.bus_mut(bus)?.play(stream).map_err(|error| {
                        anyhow::anyhow!("failed to schedule streamed sound: {error:?}")
                    })?;
                }
            }
        }
        clock.start();
        self.sequence_clocks.push((clock, start_time + last_beat));
        Ok(())
    }

    pub fn create_emitter(&mut self, id: u32, position: Vec3) -> Result<()> {
        validate_position(position, "emitter position")?;
        if self.emitters.contains_key(&id) {
            bail!("audio emitter {id} already exists");
        }
        let track = self
            .manager
            .add_spatial_sub_track(
                &self.listener,
                position,
                SpatialTrackBuilder::new().distances((1.0, 100.0)),
            )
            .map_err(|error| anyhow::anyhow!("failed to create audio emitter {id}: {error:?}"))?;
        self.emitters.insert(id, track);
        Ok(())
    }

    pub fn set_emitter_position(&mut self, id: u32, position: Vec3) -> Result<()> {
        validate_position(position, "emitter position")?;
        let emitter = self
            .emitters
            .get_mut(&id)
            .with_context(|| format!("audio emitter {id} does not exist"))?;
        emitter.set_position(position, Tween::default());
        Ok(())
    }

    pub fn play_spatial_sound(&mut self, id: u32, name: &str) -> Result<()> {
        let sound = self.assets.buffered(name)?;
        let emitter = self
            .emitters
            .get_mut(&id)
            .with_context(|| format!("audio emitter {id} does not exist"))?;
        emitter
            .play(sound)
            .map_err(|error| anyhow::anyhow!("failed to play spatial sound '{name}': {error:?}"))?;
        Ok(())
    }

    pub fn set_listener_transform(&mut self, position: Vec3, rotation: Quat) -> Result<()> {
        validate_position(position, "listener position")?;
        if !rotation.is_finite() || rotation.length_squared() <= f32::EPSILON {
            bail!("listener rotation must be finite and non-zero");
        }
        self.listener.set_position(position, Tween::default());
        self.listener
            .set_orientation(rotation.normalize(), Tween::default());
        Ok(())
    }
}

fn canonical_audio_path(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
        .with_context(|| format!("audio asset does not exist: {}", path.display()))
}

fn validate_name(name: &str, kind: &str) -> Result<()> {
    if name.trim().is_empty() {
        bail!("{kind} name cannot be empty");
    }
    Ok(())
}

fn validate_volume(volume_db: f32) -> Result<()> {
    if !volume_db.is_finite() || !(-80.0..=24.0).contains(&volume_db) {
        bail!("audio bus volume must be finite and between -80 and 24 dB");
    }
    Ok(())
}

fn validate_effect_amount(effect: BusEffect, amount: f32) -> Result<()> {
    let valid = match effect {
        BusEffect::None => amount.is_finite(),
        BusEffect::Reverb => amount.is_finite() && (0.0..=0.95).contains(&amount),
        BusEffect::Delay => amount.is_finite() && (0.01..=2.0).contains(&amount),
        BusEffect::LowPass => amount.is_finite() && (20.0..=20_000.0).contains(&amount),
    };
    if !valid {
        bail!("invalid audio effect amount for {effect:?}");
    }
    Ok(())
}

fn validate_position(position: Vec3, label: &str) -> Result<()> {
    if !position.is_finite() {
        bail!("{label} must contain only finite values");
    }
    Ok(())
}

fn validate_sequence(bpm: f64, events: &[SequenceEvent], assets: &SoundAssets) -> Result<()> {
    if !bpm.is_finite() || !(1.0..=1000.0).contains(&bpm) {
        bail!("sequence tempo must be finite and between 1 and 1000 BPM");
    }
    if events.is_empty() {
        bail!("audio sequence must contain at least one event");
    }
    for event in events {
        if !assets.entries.contains_key(&event.sound) {
            bail!("sequence references unloaded sound '{}'", event.sound);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    fn write_test_wav() -> PathBuf {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "deliria-audio-assets-{}-{id}.wav",
            std::process::id()
        ));
        let samples = [0_i16; 8];
        let data_len = (samples.len() * 2) as u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&8_000_u32.to_le_bytes());
        wav.extend_from_slice(&16_000_u32.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        fs::write(&path, wav).unwrap();
        path
    }

    #[test]
    fn buffered_assets_are_shared_by_path_and_evicted_after_last_alias() {
        let path = write_test_wav();
        let mut assets = SoundAssets::default();
        assets.load_buffered("first".to_owned(), &path).unwrap();
        assets.load_buffered("alias".to_owned(), &path).unwrap();

        assert_eq!(assets.len(), 2);
        assert_eq!(assets.buffered_len(), 1);
        assert_eq!(
            assets.buffered("first").unwrap(),
            assets.buffered("alias").unwrap()
        );

        assets.unload("first").unwrap();
        assert_eq!(assets.buffered_len(), 1);
        assets.unload("alias").unwrap();
        assert_eq!(assets.buffered_len(), 0);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn reload_refreshes_shared_buffered_asset_and_missing_names_error() {
        let path = write_test_wav();
        let mut assets = SoundAssets::default();
        assets.load_buffered("sound".to_owned(), &path).unwrap();
        let old_data = assets.buffered("sound").unwrap();

        assets.reload("sound").unwrap();

        assert_eq!(assets.buffered_len(), 1);
        assert_eq!(assets.buffered("sound").unwrap(), old_data);
        assert!(assets.reload("missing").is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_reload_keeps_the_previous_buffered_asset_available() {
        let path = write_test_wav();
        let mut assets = SoundAssets::default();
        assets.load_buffered("sound".to_owned(), &path).unwrap();
        let old_data = assets.buffered("sound").unwrap();

        fs::write(&path, b"not a wav file").unwrap();
        assert!(assets.reload("sound").is_err());
        assert_eq!(assets.buffered("sound").unwrap(), old_data);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn validates_bus_effect_and_volume_configuration() {
        assert_eq!(BusEffect::parse("reverb").unwrap(), BusEffect::Reverb);
        assert!(BusEffect::parse("compressor").is_err());
        assert!(validate_volume(f32::NAN).is_err());
        assert!(validate_volume(25.0).is_err());
        assert!(validate_effect_amount(BusEffect::Delay, 3.0).is_err());
        assert!(validate_effect_amount(BusEffect::LowPass, 1000.0).is_ok());
    }

    #[test]
    fn sequence_validation_checks_tempo_events_and_asset_names() {
        let path = write_test_wav();
        let mut assets = SoundAssets::default();
        assets.load_buffered("kick".to_owned(), &path).unwrap();
        let events = [SequenceEvent {
            sound: "kick".to_owned(),
            beat: 0,
        }];

        assert!(validate_sequence(120.0, &events, &assets).is_ok());
        assert!(validate_sequence(0.0, &events, &assets).is_err());
        assert!(validate_sequence(120.0, &[], &assets).is_err());
        assert!(
            validate_sequence(
                120.0,
                &[SequenceEvent {
                    sound: "missing".to_owned(),
                    beat: 2,
                }],
                &assets,
            )
            .is_err()
        );

        fs::remove_file(path).unwrap();
    }
}
