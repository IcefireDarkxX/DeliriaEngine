use std::{sync::Arc, time::Instant};

use anyhow::{Context, Result};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowAttributes, WindowId},
};

use crate::{audio::AudioSystem, renderer::Renderer, scene::World, scripting::ScriptRuntime};

const DEMO_SCRIPT_PATH: &str = "assets/scripts/main.lua";

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub msaa_sample_count: u32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            title: "Deliria Engine".to_owned(),
            width: 1280,
            height: 720,
            msaa_sample_count: 4,
        }
    }
}

pub fn run(config: EngineConfig) -> Result<()> {
    if config.width == 0 || config.height == 0 {
        anyhow::bail!("window dimensions must be greater than zero");
    }

    let event_loop = EventLoop::new().context("failed to create window event loop")?;
    let mut app = EngineApp {
        config,
        engine: None,
        startup_error: None,
    };
    event_loop
        .run_app(&mut app)
        .context("window event loop failed")?;

    if let Some(error) = app.startup_error {
        return Err(error);
    }
    Ok(())
}

struct EngineApp {
    config: EngineConfig,
    engine: Option<Engine>,
    startup_error: Option<anyhow::Error>,
}

impl ApplicationHandler for EngineApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.engine.is_some() {
            return;
        }

        let attributes: WindowAttributes = Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_inner_size(LogicalSize::new(self.config.width, self.config.height));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                self.startup_error = Some(error.into());
                event_loop.exit();
                return;
            }
        };

        match pollster::block_on(Engine::new(window, self.config.msaa_sample_count)) {
            Ok(engine) => self.engine = Some(engine),
            Err(error) => {
                self.startup_error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        if engine.window.id() != window_id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => engine.renderer.resize(size.width, size.height),
            WindowEvent::RedrawRequested => {
                if let Err(error) = engine.frame() {
                    self.startup_error = Some(error);
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(engine) = &self.engine {
            engine.window.request_redraw();
        }
    }
}

struct Engine {
    window: Arc<Window>,
    renderer: Renderer,
    audio: AudioSystem,
    world: World,
    scripts: ScriptRuntime,
    last_frame: Instant,
}

impl Engine {
    async fn new(window: Arc<Window>, msaa_sample_count: u32) -> Result<Self> {
        let renderer = Renderer::new(Arc::clone(&window), msaa_sample_count).await?;
        let mut audio = AudioSystem::new().context("failed to initialize engine audio")?;
        let script_source = std::fs::read_to_string(DEMO_SCRIPT_PATH)
            .with_context(|| format!("failed to read game script at {DEMO_SCRIPT_PATH}"))?;
        let scripts = ScriptRuntime::new(&script_source)?;
        let mut world = World::default();
        scripts.update(0.0, &mut world)?;
        audio.apply_commands(scripts.take_audio_commands())?;

        Ok(Self {
            window,
            renderer,
            audio,
            world,
            scripts,
            last_frame: Instant::now(),
        })
    }

    fn frame(&mut self) -> Result<()> {
        let now = Instant::now();
        let delta_seconds = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        self.scripts.update(delta_seconds, &mut self.world)?;
        self.audio
            .apply_commands(self.scripts.take_audio_commands())?;
        self.world.step_physics(delta_seconds);
        self.renderer.render(&self.world)
    }
}
