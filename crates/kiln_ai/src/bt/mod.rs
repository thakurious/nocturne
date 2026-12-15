//! Behaviour tree runtime, generic over a user context `C` (the game's world access).
//!
//! Informed by the BehaviorTree.CPP guide (reactive ticks with cancellation: reactive composites
//! re-tick earlier children every tick and `halt` the running child that loses selection; each node
//! owns its run state; halting an idle node is a no-op so cleanup happens exactly once) and LimboAI
//! (task lifecycle: elapsed time accumulates only while running; abort visits children then self).
//!
//! * A tree is built once per agent (`BehaviorTree::new(root)`); nodes keep their own run state.
//! * Leaves are closures over `&mut Tick<C>` which exposes `ctx`, the blackboard, `dt` and tree time.
//! * `tree.debug_trace()` gives the running path, e.g. `Root > Combat > Strafe`.

mod blackboard;
mod nodes;

pub use blackboard::{BbSchema, BbType, Blackboard, Key, Value};
pub use nodes::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Success,
    Failure,
    Running,
}

/// Everything a node may touch during one tick.
pub struct Tick<'a, C> {
    pub ctx: &'a mut C,
    pub bb: &'a mut Blackboard,
    pub dt: f32,
    /// Seconds of tree time accumulated by `BehaviorTree::tick` (not wall-clock).
    pub time: f32,
}

pub trait Node<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status;
    /// Abort: stop whatever is running and reset. Must be a no-op when nothing is running.
    fn halt(&mut self, t: &mut Tick<C>);
    fn name(&self) -> &str;
    /// Append the running path below this node (the node's own name first).
    fn trace(&self, out: &mut String);
    fn is_running(&self) -> bool;
}

pub type N<C> = Box<dyn Node<C>>;

pub struct BehaviorTree<C> {
    root: N<C>,
    pub bb: Blackboard,
    time: f32,
    last: Status,
}

impl<C> BehaviorTree<C> {
    pub fn new(root: N<C>, schema: &BbSchema) -> Self {
        Self { root, bb: Blackboard::new(schema), time: 0.0, last: Status::Failure }
    }
    pub fn tick(&mut self, ctx: &mut C, dt: f32) -> Status {
        self.time += dt;
        let mut t = Tick { ctx, bb: &mut self.bb, dt, time: self.time };
        self.last = self.root.tick(&mut t);
        self.last
    }
    /// Abort the whole tree (agent died, was stunned, switched to a script...).
    pub fn halt(&mut self, ctx: &mut C) {
        let mut t = Tick { ctx, bb: &mut self.bb, dt: 0.0, time: self.time };
        self.root.halt(&mut t);
    }
    pub fn last_status(&self) -> Status {
        self.last
    }
    pub fn time(&self) -> f32 {
        self.time
    }
    /// Currently running path, `Root > Selector > Sequence > Action` (empty tail when idle).
    pub fn debug_trace(&self) -> String {
        let mut s = String::new();
        self.root.trace(&mut s);
        s
    }
}
