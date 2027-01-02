use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::mem::size_of;
use std::path::PathBuf;

use crate::budget::HeldBytes;

/// The memory a value owns outside its own bytes; `#[derive(HeldMemory)]` adds up every field.
pub trait HeldMemory {
    fn held_bytes(&self) -> HeldBytes;
}

fn cpu_bytes(byte_count: usize) -> HeldBytes {
    HeldBytes {
        cpu: byte_count as u64,
        gpu: 0,
    }
}

fn sum_held<'a, T: HeldMemory + 'a>(values: impl IntoIterator<Item = &'a T>) -> HeldBytes {
    values.into_iter().map(HeldMemory::held_bytes).sum()
}

macro_rules! own_no_memory {
    ($($owner:ty),* $(,)?) => {
        $(
            impl HeldMemory for $owner {
                fn held_bytes(&self) -> HeldBytes {
                    HeldBytes::default()
                }
            }
        )*
    };
}

own_no_memory!(
    (),
    bool,
    char,
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    f32,
    f64,
    &'static str,
    std::any::TypeId,
    glam::Vec2,
    glam::Vec3,
    glam::Vec3A,
    glam::Vec4,
    glam::Quat,
    glam::Mat3,
    glam::Mat4,
    glam::IVec2,
    glam::IVec3,
    glam::IVec4,
    glam::UVec2,
    glam::UVec3,
    glam::UVec4,
);

impl<T: ?Sized> HeldMemory for PhantomData<T> {
    fn held_bytes(&self) -> HeldBytes {
        HeldBytes::default()
    }
}

impl HeldMemory for String {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.capacity())
    }
}

impl HeldMemory for PathBuf {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.capacity())
    }
}

impl<T: HeldMemory + ?Sized> HeldMemory for Box<T> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(std::mem::size_of_val::<T>(self)) + T::held_bytes(self)
    }
}

impl<T: HeldMemory> HeldMemory for Option<T> {
    fn held_bytes(&self) -> HeldBytes {
        sum_held(self)
    }
}

impl<T: HeldMemory, const LENGTH: usize> HeldMemory for [T; LENGTH] {
    fn held_bytes(&self) -> HeldBytes {
        sum_held(self)
    }
}

impl<T: HeldMemory> HeldMemory for Vec<T> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.capacity() * size_of::<T>()) + sum_held(self)
    }
}

impl<T: HeldMemory> HeldMemory for VecDeque<T> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.capacity() * size_of::<T>()) + sum_held(self)
    }
}

impl<K: HeldMemory, V: HeldMemory, S> HeldMemory for HashMap<K, V, S> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.capacity() * size_of::<(K, V)>())
            + sum_held(self.keys())
            + sum_held(self.values())
    }
}

impl<T: HeldMemory, S> HeldMemory for HashSet<T, S> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.capacity() * size_of::<T>()) + sum_held(self)
    }
}

impl<K: HeldMemory, V: HeldMemory> HeldMemory for BTreeMap<K, V> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.len() * size_of::<(K, V)>())
            + sum_held(self.keys())
            + sum_held(self.values())
    }
}

impl<T: HeldMemory> HeldMemory for BTreeSet<T> {
    fn held_bytes(&self) -> HeldBytes {
        cpu_bytes(self.len() * size_of::<T>()) + sum_held(self)
    }
}

impl<A: HeldMemory, B: HeldMemory> HeldMemory for (A, B) {
    fn held_bytes(&self) -> HeldBytes {
        self.0.held_bytes() + self.1.held_bytes()
    }
}

impl<A: HeldMemory, B: HeldMemory, C: HeldMemory> HeldMemory for (A, B, C) {
    fn held_bytes(&self) -> HeldBytes {
        self.0.held_bytes() + self.1.held_bytes() + self.2.held_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(thyllore_history_derive::HeldMemory)]
    struct Mesh {
        positions: Vec<[f32; 3]>,
        name: String,
        #[held(with = buffer_bytes)]
        buffer: GpuBuffer,
        #[held(skip = "shared with the scene")]
        _shared_palette: std::rc::Rc<Vec<u8>>,
    }

    struct GpuBuffer {
        byte_count: u64,
    }

    fn buffer_bytes(buffer: &GpuBuffer) -> HeldBytes {
        HeldBytes {
            cpu: 0,
            gpu: buffer.byte_count,
        }
    }

    #[derive(thyllore_history_derive::HeldMemory)]
    enum Presence<Kept> {
        Attached,
        Detached(Kept),
        Replaced { before: Kept, after: Kept },
    }

    fn mesh() -> Mesh {
        Mesh {
            positions: Vec::with_capacity(4),
            name: String::with_capacity(8),
            buffer: GpuBuffer { byte_count: 100 },
            _shared_palette: std::rc::Rc::new(vec![0; 1000]),
        }
    }

    #[test]
    fn a_struct_holds_what_its_fields_hold_except_the_skipped_ones() {
        assert_eq!(mesh().held_bytes(), HeldBytes { cpu: 56, gpu: 100 });
    }

    #[test]
    fn an_enum_holds_the_fields_of_its_variant() {
        let detached = Presence::Detached(mesh());
        let replaced = Presence::Replaced {
            before: mesh(),
            after: mesh(),
        };

        assert_eq!(
            Presence::<Mesh>::Attached.held_bytes(),
            HeldBytes::default()
        );
        assert_eq!(detached.held_bytes(), HeldBytes { cpu: 56, gpu: 100 });
        assert_eq!(replaced.held_bytes(), HeldBytes { cpu: 112, gpu: 200 });
    }

    #[test]
    fn a_collection_holds_its_slots_and_what_its_elements_hold() {
        let names = vec![String::with_capacity(10), String::with_capacity(20)];
        let slot_bytes = (names.capacity() * size_of::<String>()) as u64;

        assert_eq!(names.held_bytes().cpu, slot_bytes + 30);
        assert_eq!(Some(Box::new(7_u64)).held_bytes().cpu, 8);
    }
}
