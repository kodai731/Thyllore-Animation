use thyllore_anim_core::editable::SourceClipId;

#[derive(Clone, Debug, PartialEq, thyllore_history_core::HeldMemory)]
pub struct PoseEntry {
    pub id: SourceClipId,
    pub captured_time: f32,
}

/// Which clips of the library are poses, in the order they were saved.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct PoseLibrary {
    pub poses: Vec<PoseEntry>,
}

crate::startup_resource!(PoseLibrary, Editor);

impl PoseLibrary {
    pub fn add_pose(&mut self, id: SourceClipId, captured_time: f32) {
        self.poses.push(PoseEntry { id, captured_time });
    }

    pub fn remove_pose(&mut self, id: SourceClipId) {
        self.poses.retain(|entry| entry.id != id);
    }

    pub fn contains(&self, id: SourceClipId) -> bool {
        self.poses.iter().any(|entry| entry.id == id)
    }

    pub fn pose_ids(&self) -> Vec<SourceClipId> {
        self.poses.iter().map(|entry| entry.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_state() {
        let lib = PoseLibrary::default();
        assert!(lib.poses.is_empty());
    }

    #[test]
    fn test_add_and_remove_pose() {
        let mut lib = PoseLibrary::default();
        lib.add_pose(10, 1.0);
        lib.add_pose(20, 2.5);
        assert!(lib.contains(10));
        assert!(lib.contains(20));

        lib.remove_pose(10);

        assert_eq!(lib.pose_ids(), vec![20]);
    }

    #[test]
    fn removing_a_clip_that_is_not_a_pose_removes_nothing() {
        let mut lib = PoseLibrary::default();
        lib.add_pose(10, 1.0);

        lib.remove_pose(99);

        assert_eq!(lib.pose_ids(), vec![10]);
    }

    #[test]
    fn test_pose_ids() {
        let mut lib = PoseLibrary::default();
        lib.add_pose(5, 0.0);
        lib.add_pose(15, 3.0);
        let ids = lib.pose_ids();
        assert_eq!(ids, vec![5, 15]);
    }
}
