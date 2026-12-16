//! Typed blackboard: a small enum-valued store keyed by interned integer ids.
//! Keys are defined once in a `BbSchema` (the only place strings are hashed/compared); at tick time every
//! access is an array index. `Key<T>` carries the value type so `get`/`set` are type-checked.

use glam::Vec3;
use std::marker::PhantomData;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    None,
    Bool(bool),
    I32(i32),
    F32(f32),
    Vec3(Vec3),
    /// Opaque id (entity handle, target id...).
    Id(u64),
}

/// Rust types storable in the blackboard.
pub trait BbType: Copy {
    fn wrap(self) -> Value;
    fn unwrap(v: &Value) -> Option<Self>;
}
macro_rules! bb_type {
    ($t:ty, $v:ident) => {
        impl BbType for $t {
            fn wrap(self) -> Value {
                Value::$v(self)
            }
            fn unwrap(v: &Value) -> Option<Self> {
                if let Value::$v(x) = v {
                    Some(*x)
                } else {
                    None
                }
            }
        }
    };
}
bb_type!(bool, Bool);
bb_type!(i32, I32);
bb_type!(f32, F32);
bb_type!(Vec3, Vec3);
bb_type!(u64, Id);

pub struct Key<T> {
    pub(crate) id: u16,
    _t: PhantomData<T>,
}
impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Key<T> {}
impl<T> std::fmt::Debug for Key<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Key({})", self.id)
    }
}
impl<T> Key<T> {
    pub fn index(&self) -> usize {
        self.id as usize
    }
}

#[derive(Clone, Debug, Default)]
pub struct BbSchema {
    names: Vec<String>,
}

impl BbSchema {
    pub fn new() -> Self {
        Self::default()
    }
    /// Define (or look up, if the name exists) a key. Call at setup time only.
    pub fn define<T: BbType>(&mut self, name: &str) -> Key<T> {
        let id = match self.names.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.names.push(name.to_string());
                self.names.len() - 1
            }
        };
        Key { id: id as u16, _t: PhantomData }
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
    pub fn name(&self, i: usize) -> &str {
        &self.names[i]
    }
}

#[derive(Clone, Debug, Default)]
pub struct Blackboard {
    vals: Vec<Value>,
}

impl Blackboard {
    pub fn new(schema: &BbSchema) -> Self {
        Self { vals: vec![Value::None; schema.len()] }
    }
    #[inline]
    pub fn set<T: BbType>(&mut self, k: Key<T>, v: T) {
        let i = k.index();
        if i >= self.vals.len() {
            self.vals.resize(i + 1, Value::None);
        }
        self.vals[i] = v.wrap();
    }
    #[inline]
    pub fn get<T: BbType>(&self, k: Key<T>) -> Option<T> {
        self.vals.get(k.index()).and_then(T::unwrap)
    }
    #[inline]
    pub fn get_or<T: BbType>(&self, k: Key<T>, default: T) -> T {
        self.get(k).unwrap_or(default)
    }
    pub fn has<T: BbType>(&self, k: Key<T>) -> bool {
        self.get(k).is_some()
    }
    pub fn unset<T: BbType>(&mut self, k: Key<T>) {
        if let Some(v) = self.vals.get_mut(k.index()) {
            *v = Value::None;
        }
    }
    pub fn clear(&mut self) {
        self.vals.iter_mut().for_each(|v| *v = Value::None);
    }
}
