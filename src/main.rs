use deliria_engine::{EngineConfig, run};

fn main() -> anyhow::Result<()> {
    run(EngineConfig::default())
}
