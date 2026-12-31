use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result, bail};
use glam::{Quat, Vec3};
use kira::{
    AudioManager, AudioManagerSettings, DefaultBackend, Tween,
    listener::ListenerHandle,
    sound::static_sound::StaticSoundData,
    track::{SpatialTrackBuilder, SpatialTrackHandle},
};

#[derive(Debug)]
pub(crate) enum AudioCommand {
    LoadSound { name: String, path: String },
    PlaySound { name: String },
    CreateEmitter { id: u32, position: Vec3 },
    SetEmitterPosition { id: u32, position: Vec3 },
    PlaySpatialSound { id: u32, name: String },
    SetListenerTransform { position: Vec3, rotation: Quat },
}

pub struct AudioSystem {
    manager: AudioManager<DefaultBackend>,
    listener: ListenerHandle,
    sounds: HashMap<String, StaticSoundData>,
    emitters: HashMap<u32, SpatialTrackHandle>,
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
            sounds: HashMap::new(),
            emitters: HashMap::new(),
        })
    }

    pub(crate) fn apply_commands(&mut self, commands: Vec<AudioCommand>) -> Result<()> {
        for command in commands {
            match command {
                AudioCommand::LoadSound { name, path } => self.load_sound(name, path)?,
                AudioCommand::PlaySound { name } => self.play_sound(&name)?,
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
        let name = name.into();
        if name.trim().is_empty() {
            bail!("sound name cannot be empty");
        }
        let data = StaticSoundData::from_file(path.as_ref()).with_context(|| {
            format!(
                "failed to load sound '{}' from {}",
                name,
                path.as_ref().display()
            )
        })?;
        self.sounds.insert(name, data);
        Ok(())
    }

    pub fn play_sound(&mut self, name: &str) -> Result<()> {
        let sound = self
            .sounds
            .get(name)
            .with_context(|| format!("sound '{name}' has not been loaded"))?;
        self.manager
            .play(sound.clone())
            .map_err(|error| anyhow::anyhow!("failed to play sound '{name}': {error:?}"))?;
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
        let sound = self
            .sounds
            .get(name)
            .with_context(|| format!("sound '{name}' has not been loaded"))?;
        let emitter = self
            .emitters
            .get_mut(&id)
            .with_context(|| format!("audio emitter {id} does not exist"))?;
        emitter
            .play(sound.clone())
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

fn validate_position(position: Vec3, label: &str) -> Result<()> {
    if !position.is_finite() {
        bail!("{label} must contain only finite values");
    }
    Ok(())
}
