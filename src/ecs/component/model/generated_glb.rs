/// The GLB a generated model was built from; a model loaded from a file has a `ModelSource` instead.
#[derive(Clone, PartialEq, thyllore_history_core::Recorded)]
#[history(heap_bytes = GeneratedGlb::heap_bytes)]
pub struct GeneratedGlb {
    pub bytes: Vec<u8>,
}

impl GeneratedGlb {
    fn heap_bytes(&self) -> usize {
        self.bytes.len()
    }
}
