use anyhow::{ensure, Result};

use crate::ecs::resource::{OutputCommand, OutputQueue};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_history_core::{HeldBytes, HistoryEntry};

/// The hidden triangles of each mesh an edit of the hidden mask rewrote, by mesh index.
pub type MeshMasks = Vec<(usize, Vec<u32>)>;

/// The index buffers a hidden mask edit rewrote: holds their masks on the other side of the edit.
#[derive(Debug)]
pub struct HiddenMaskEdit {
    applied: MeshMasks,
    other: MeshMasks,
    description: &'static str,
}

impl HiddenMaskEdit {
    pub fn new(before: MeshMasks, applied: MeshMasks, description: &'static str) -> Self {
        Self {
            applied,
            other: before,
            description,
        }
    }
}

impl HistoryEntry<SceneEditFamily> for HiddenMaskEdit {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        let mesh_count = scene.graphics.meshes.len();
        for (mesh_index, _) in &self.other {
            ensure!(
                *mesh_index < mesh_count,
                "mesh {mesh_index} of the hidden mask left the scene"
            );
        }
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        scene
            .world
            .resource_mut::<OutputQueue>()
            .push(OutputCommand::ApplyHiddenTriangles {
                meshes: self.other.clone(),
            });
        std::mem::swap(&mut self.applied, &mut self.other);
        Ok(())
    }

    fn held_bytes(&self) -> HeldBytes {
        let mask_bytes = |masks: &MeshMasks| -> usize {
            masks
                .iter()
                .map(|(_, hidden_triangles)| std::mem::size_of_val(hidden_triangles.as_slice()))
                .sum()
        };

        HeldBytes {
            cpu: (mask_bytes(&self.applied) + mask_bytes(&self.other)) as u64,
            gpu: 0,
        }
    }
}
