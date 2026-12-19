use std::fs;
use std::path::Path;

use crate::helm::systems::reading_memory::ReadingMemory;

pub const READING_MEMORY_PATH: &str = ".config/helm_reading_memory.ron";

pub fn load_reading_memory(path: &Path) -> ReadingMemory {
    match fs::read_to_string(path) {
        Ok(content) => ron::from_str(&content).unwrap_or_else(|e| {
            log_warn!("Failed to parse helm reading memory: {}", e);
            ReadingMemory::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ReadingMemory::default(),
        Err(e) => {
            log_warn!("Failed to read helm reading memory: {}", e);
            ReadingMemory::default()
        }
    }
}

pub fn save_reading_memory(path: &Path, memory: &ReadingMemory) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = ron::ser::to_string_pretty(memory, ron::ser::PrettyConfig::new())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(path, content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::route::Route;
    use crate::helm::systems::reading_memory::{settle_with_memory, SettledDecision};
    use crate::helm::systems::router::RouterDecision;

    #[test]
    fn a_saved_memory_answers_the_same_wording_after_loading() {
        let path = std::env::temp_dir().join("helm_reading_memory_roundtrip.ron");
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::StopAnimation);

        save_reading_memory(&path, &memory).expect("the memory file is written");
        let loaded = load_reading_memory(&path);
        let _ = fs::remove_file(&path);

        let question = RouterDecision::Clarify {
            candidates: vec![(Route::PauseAnimation, 0.99), (Route::StopAnimation, 0.03)],
        };
        assert!(matches!(
            settle_with_memory(question, "止めて", &loaded),
            SettledDecision::FromMemory(_)
        ));
    }

    #[test]
    fn a_missing_or_broken_file_loads_as_an_empty_memory() {
        let missing = std::env::temp_dir().join("helm_reading_memory_missing.ron");
        assert!(load_reading_memory(&missing).is_empty());

        let broken = std::env::temp_dir().join("helm_reading_memory_broken.ron");
        fs::write(&broken, "not ron {{{").expect("the fixture is written");
        let loaded = load_reading_memory(&broken);
        let _ = fs::remove_file(&broken);
        assert!(loaded.is_empty());
    }
}
