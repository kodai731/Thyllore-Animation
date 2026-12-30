/// How many GPU primitives the scene had when its acceleration structures were last built.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct BuiltGpuPrimitives {
    pub count: usize,
}

crate::startup_resource!(BuiltGpuPrimitives, CoreResources);
