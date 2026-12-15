//! Concrete nodes and the builder functions that make trees read clearly:
//!
//! ```ignore
//! let root = sel_r("root", vec![
//!     seq_r("combat", vec![cond("sees_player", |t| t.ctx.sees_player), action("strafe", |t| t.ctx.strafe(t.dt))]),
//!     action("patrol", |t| t.ctx.patrol(t.dt)),
//! ]);
//! ```
//! `seq`/`sel` have memory (resume at the running child); `seq_r`/`sel_r` are reactive (re-tick from the
//! first child each tick and halt a running child that loses selection).

use super::{Node, Status, Tick, N};

type TickFn<C> = Box<dyn FnMut(&mut Tick<C>) -> Status>;
type HaltFn<C> = Box<dyn FnMut(&mut Tick<C>)>;

// ------------------------------------------------------------------ leaves

pub struct Action<C> {
    name: String,
    f: TickFn<C>,
    on_halt: Option<HaltFn<C>>,
    running: bool,
}

impl<C> Node<C> for Action<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        let s = (self.f)(t);
        self.running = s == Status::Running;
        s
    }
    fn halt(&mut self, t: &mut Tick<C>) {
        if self.running {
            self.running = false;
            if let Some(h) = self.on_halt.as_mut() {
                h(t);
            }
        }
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
    }
    fn is_running(&self) -> bool {
        self.running
    }
}

/// Leaf from a closure returning a `Status`.
pub fn action<C: 'static>(name: &str, f: impl FnMut(&mut Tick<C>) -> Status + 'static) -> N<C> {
    Box::new(Action { name: name.into(), f: Box::new(f), on_halt: None, running: false })
}

/// Leaf with cleanup: `on_halt` runs exactly once when the node is aborted while Running.
pub fn action_with_halt<C: 'static>(
    name: &str,
    f: impl FnMut(&mut Tick<C>) -> Status + 'static,
    on_halt: impl FnMut(&mut Tick<C>) + 'static,
) -> N<C> {
    Box::new(Action { name: name.into(), f: Box::new(f), on_halt: Some(Box::new(on_halt)), running: false })
}

/// Stateful leaf: `start` runs on the first tick of each run, then `update` every tick (including the
/// first); `on_halt` on abort while Running.
pub fn action_stateful<C: 'static>(
    name: &str,
    start: impl FnMut(&mut Tick<C>) + 'static,
    update: impl FnMut(&mut Tick<C>) -> Status + 'static,
    on_halt: impl FnMut(&mut Tick<C>) + 'static,
) -> N<C> {
    Box::new(Stateful { name: name.into(), start: Box::new(start), update: Box::new(update), on_halt: Box::new(on_halt), running: false })
}

struct Stateful<C> {
    name: String,
    start: HaltFn<C>,
    update: TickFn<C>,
    on_halt: HaltFn<C>,
    running: bool,
}

impl<C> Node<C> for Stateful<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        if !self.running {
            (self.start)(t);
        }
        let s = (self.update)(t);
        self.running = s == Status::Running;
        s
    }
    fn halt(&mut self, t: &mut Tick<C>) {
        if self.running {
            self.running = false;
            (self.on_halt)(t);
        }
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
    }
    fn is_running(&self) -> bool {
        self.running
    }
}

/// Condition leaf: true => Success, false => Failure.
pub fn cond<C: 'static>(name: &str, mut f: impl FnMut(&mut Tick<C>) -> bool + 'static) -> N<C> {
    action(name, move |t| if f(t) { Status::Success } else { Status::Failure })
}

/// Waits `secs` of tree time (Running until then, then Success). Forgets its start time when halted.
pub fn wait<C: 'static>(name: &str, secs: f32) -> N<C> {
    Box::new(Wait { name: name.into(), secs, started: None })
}

struct Wait {
    name: String,
    secs: f32,
    started: Option<f32>,
}

impl<C> Node<C> for Wait {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        let s = *self.started.get_or_insert(t.time);
        if t.time - s >= self.secs {
            self.started = None;
            Status::Success
        } else {
            Status::Running
        }
    }
    fn halt(&mut self, _t: &mut Tick<C>) {
        self.started = None;
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
    }
    fn is_running(&self) -> bool {
        self.started.is_some()
    }
}

// ------------------------------------------------------------------ sequence / selector

pub struct Control<C> {
    name: String,
    children: Vec<N<C>>,
    /// Status that lets the scan continue (Success for sequences, Failure for selectors).
    continue_on: Status,
    reactive: bool,
    cursor: usize,
    running: Option<usize>,
}

impl<C> Control<C> {
    fn reset(&mut self) {
        self.cursor = 0;
        self.running = None;
    }
}

impl<C> Node<C> for Control<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        let n = self.children.len();
        let start = if self.reactive { 0 } else { self.cursor };
        let prev = self.running;
        let mut result = self.continue_on;
        let mut now_running = None;
        for i in start..n {
            let s = self.children[i].tick(t);
            if s == Status::Running {
                now_running = Some(i);
                result = Status::Running;
                break;
            }
            if s != self.continue_on {
                result = s;
                break;
            }
        }
        // abort a previously running child that lost selection
        if let Some(p) = prev {
            if now_running != Some(p) {
                self.children[p].halt(t);
            }
        }
        match now_running {
            Some(i) => {
                self.cursor = i;
                self.running = Some(i);
            }
            None => self.reset(),
        }
        result
    }
    fn halt(&mut self, t: &mut Tick<C>) {
        if let Some(p) = self.running {
            self.children[p].halt(t);
        }
        self.reset();
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
        if let Some(i) = self.running {
            out.push_str(" > ");
            self.children[i].trace(out);
        }
    }
    fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

fn control<C>(name: &str, children: Vec<N<C>>, continue_on: Status, reactive: bool) -> N<C>
where
    C: 'static,
{
    Box::new(Control { name: name.into(), children, continue_on, reactive, cursor: 0, running: None })
}

/// Sequence with memory: resumes at the running child, does not re-check earlier children.
pub fn seq<C: 'static>(name: &str, children: Vec<N<C>>) -> N<C> {
    control(name, children, Status::Success, false)
}
/// Reactive sequence: re-ticks from the first child every tick; aborts the running child if an earlier
/// condition fails.
pub fn seq_r<C: 'static>(name: &str, children: Vec<N<C>>) -> N<C> {
    control(name, children, Status::Success, true)
}
/// Selector (fallback) with memory.
pub fn sel<C: 'static>(name: &str, children: Vec<N<C>>) -> N<C> {
    control(name, children, Status::Failure, false)
}
/// Reactive selector: a higher-priority child that starts succeeding/running pre-empts and aborts the
/// running lower-priority child.
pub fn sel_r<C: 'static>(name: &str, children: Vec<N<C>>) -> N<C> {
    control(name, children, Status::Failure, true)
}

// ------------------------------------------------------------------ parallel

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// Every child.
    All,
    /// At least one child.
    One,
    /// At least this many children.
    AtLeast(usize),
}

impl Policy {
    fn met(self, count: usize, n: usize) -> bool {
        match self {
            Policy::All => n > 0 && count >= n,
            Policy::One => count >= 1,
            Policy::AtLeast(k) => count >= k,
        }
    }
}

pub struct Parallel<C> {
    name: String,
    children: Vec<N<C>>,
    success: Policy,
    failure: Policy,
    done: Vec<Option<Status>>,
    running: bool,
}

impl<C> Parallel<C> {
    fn reset(&mut self) {
        self.done.iter_mut().for_each(|d| *d = None);
        self.running = false;
    }
}

impl<C> Node<C> for Parallel<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        let n = self.children.len();
        for i in 0..n {
            if self.done[i].is_none() {
                match self.children[i].tick(t) {
                    Status::Running => {}
                    s => self.done[i] = Some(s),
                }
            }
        }
        let succ = self.done.iter().filter(|d| **d == Some(Status::Success)).count();
        let fail = self.done.iter().filter(|d| **d == Some(Status::Failure)).count();
        let result = if self.failure.met(fail, n) {
            Some(Status::Failure)
        } else if self.success.met(succ, n) {
            Some(Status::Success)
        } else if succ + fail == n {
            // everyone finished but no policy fired: decide by majority-neutral rule (failure)
            Some(Status::Failure)
        } else {
            None
        };
        match result {
            Some(r) => {
                for c in self.children.iter_mut() {
                    c.halt(t);
                }
                self.reset();
                r
            }
            None => {
                self.running = true;
                Status::Running
            }
        }
    }
    fn halt(&mut self, t: &mut Tick<C>) {
        for c in self.children.iter_mut() {
            c.halt(t);
        }
        self.reset();
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
        let mut first = true;
        for (i, c) in self.children.iter().enumerate() {
            if self.done[i].is_none() && c.is_running() {
                out.push_str(if first { " > [" } else { " | " });
                first = false;
                c.trace(out);
            }
        }
        if !first {
            out.push(']');
        }
    }
    fn is_running(&self) -> bool {
        self.running
    }
}

pub fn parallel<C: 'static>(name: &str, success: Policy, failure: Policy, children: Vec<N<C>>) -> N<C> {
    let n = children.len();
    Box::new(Parallel { name: name.into(), children, success, failure, done: vec![None; n], running: false })
}

// ------------------------------------------------------------------ decorators

enum DKind {
    Inverter,
    Succeeder,
    Failer,
    Repeat(Option<u32>),
    Retry(Option<u32>),
    Cooldown(f32),
    Timeout(f32),
}

pub struct Decorator<C> {
    name: String,
    kind: DKind,
    child: N<C>,
    count: u32,
    ready_at: f32,
    started: Option<f32>,
    active: bool,
}

impl<C> Decorator<C> {
    fn finish(&mut self, s: Status) -> Status {
        self.count = 0;
        self.started = None;
        self.active = false;
        s
    }
}

impl<C> Node<C> for Decorator<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        match self.kind {
            DKind::Cooldown(secs) => {
                if !self.active && t.time < self.ready_at {
                    return Status::Failure;
                }
                let s = self.child.tick(t);
                if s == Status::Running {
                    self.active = true;
                    return s;
                }
                self.ready_at = t.time + secs;
                self.finish(s)
            }
            DKind::Timeout(secs) => {
                let start = *self.started.get_or_insert(t.time);
                let s = self.child.tick(t);
                if s == Status::Running {
                    if t.time - start >= secs {
                        self.child.halt(t);
                        return self.finish(Status::Failure);
                    }
                    self.active = true;
                    return s;
                }
                self.finish(s)
            }
            _ => {
                let s = self.child.tick(t);
                match (&self.kind, s) {
                    (_, Status::Running) => {
                        self.active = true;
                        Status::Running
                    }
                    (DKind::Inverter, Status::Success) => self.finish(Status::Failure),
                    (DKind::Inverter, Status::Failure) => self.finish(Status::Success),
                    (DKind::Succeeder, _) => self.finish(Status::Success),
                    (DKind::Failer, _) => self.finish(Status::Failure),
                    (DKind::Repeat(n), Status::Success) => {
                        self.count += 1;
                        if n.map_or(false, |n| self.count >= n) {
                            self.finish(Status::Success)
                        } else {
                            self.active = true;
                            Status::Running
                        }
                    }
                    (DKind::Repeat(_), Status::Failure) => self.finish(Status::Failure),
                    (DKind::Retry(_), Status::Success) => self.finish(Status::Success),
                    (DKind::Retry(n), Status::Failure) => {
                        self.count += 1;
                        if n.map_or(false, |n| self.count >= n) {
                            self.finish(Status::Failure)
                        } else {
                            self.active = true;
                            Status::Running
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
    fn halt(&mut self, t: &mut Tick<C>) {
        self.child.halt(t);
        self.count = 0;
        self.started = None;
        self.active = false;
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
        if self.child.is_running() {
            out.push_str(" > ");
            self.child.trace(out);
        }
    }
    fn is_running(&self) -> bool {
        self.active
    }
}

fn deco<C: 'static>(name: &str, kind: DKind, child: N<C>) -> N<C> {
    Box::new(Decorator { name: name.into(), kind, child, count: 0, ready_at: f32::NEG_INFINITY, started: None, active: false })
}

pub fn inverter<C: 'static>(child: N<C>) -> N<C> {
    deco("Not", DKind::Inverter, child)
}
pub fn succeeder<C: 'static>(child: N<C>) -> N<C> {
    deco("AlwaysSucceed", DKind::Succeeder, child)
}
pub fn failer<C: 'static>(child: N<C>) -> N<C> {
    deco("AlwaysFail", DKind::Failer, child)
}
/// Repeat the child `n` times (Success when done); `None` = forever. Fails if the child fails.
pub fn repeat<C: 'static>(n: Option<u32>, child: N<C>) -> N<C> {
    deco("Repeat", DKind::Repeat(n), child)
}
/// Retry the child until it succeeds, at most `n` attempts (`None` = forever), one attempt per tick.
pub fn retry_until_success<C: 'static>(n: Option<u32>, child: N<C>) -> N<C> {
    deco("Retry", DKind::Retry(n), child)
}
/// After the child finishes, fail for `secs` of tree time before allowing it to run again.
pub fn cooldown<C: 'static>(secs: f32, child: N<C>) -> N<C> {
    deco("Cooldown", DKind::Cooldown(secs), child)
}
/// Abort (halt) the child and fail if it has been Running for `secs`.
pub fn timeout<C: 'static>(secs: f32, child: N<C>) -> N<C> {
    deco("Timeout", DKind::Timeout(secs), child)
}

pub struct Guard<C> {
    name: String,
    cond: Box<dyn FnMut(&mut Tick<C>) -> bool>,
    child: N<C>,
}

impl<C> Node<C> for Guard<C> {
    fn tick(&mut self, t: &mut Tick<C>) -> Status {
        if (self.cond)(t) {
            self.child.tick(t)
        } else {
            self.child.halt(t);
            Status::Failure
        }
    }
    fn halt(&mut self, t: &mut Tick<C>) {
        self.child.halt(t);
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn trace(&self, out: &mut String) {
        out.push_str(&self.name);
        if self.child.is_running() {
            out.push_str(" > ");
            self.child.trace(out);
        }
    }
    fn is_running(&self) -> bool {
        self.child.is_running()
    }
}

/// Conditional guard: the condition is re-evaluated EVERY tick; when false the child is aborted and the
/// guard fails (a reactive condition in a single node, works inside memory composites too).
pub fn guard<C: 'static>(name: &str, cond: impl FnMut(&mut Tick<C>) -> bool + 'static, child: N<C>) -> N<C> {
    Box::new(Guard { name: name.into(), cond: Box::new(cond), child })
}

// ------------------------------------------------------------------ builder bound to a context type

/// Builder with the context type fixed, so closure parameters infer without annotations:
///
/// ```ignore
/// let b = Build::<Ctx>::new();
/// let root = b.sel_r("root", vec![b.action("idle", |t| { t.ctx.idle(); Status::Running })]);
/// ```
/// (The free functions work too, but Rust needs `|t: &mut Tick<Ctx>|` or turbofish on them.)
pub struct Build<C>(std::marker::PhantomData<fn(&mut C)>);

impl<C: 'static> Default for Build<C> {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(clippy::new_without_default)]
impl<C: 'static> Build<C> {
    pub fn new() -> Self {
        Self(std::marker::PhantomData)
    }
    pub fn action(&self, name: &str, f: impl FnMut(&mut Tick<C>) -> Status + 'static) -> N<C> {
        action(name, f)
    }
    pub fn action_with_halt(&self, name: &str, f: impl FnMut(&mut Tick<C>) -> Status + 'static, h: impl FnMut(&mut Tick<C>) + 'static) -> N<C> {
        action_with_halt(name, f, h)
    }
    pub fn action_stateful(
        &self,
        name: &str,
        start: impl FnMut(&mut Tick<C>) + 'static,
        update: impl FnMut(&mut Tick<C>) -> Status + 'static,
        h: impl FnMut(&mut Tick<C>) + 'static,
    ) -> N<C> {
        action_stateful(name, start, update, h)
    }
    pub fn cond(&self, name: &str, f: impl FnMut(&mut Tick<C>) -> bool + 'static) -> N<C> {
        cond(name, f)
    }
    pub fn wait(&self, name: &str, secs: f32) -> N<C> {
        wait(name, secs)
    }
    pub fn seq(&self, name: &str, c: Vec<N<C>>) -> N<C> {
        seq(name, c)
    }
    pub fn seq_r(&self, name: &str, c: Vec<N<C>>) -> N<C> {
        seq_r(name, c)
    }
    pub fn sel(&self, name: &str, c: Vec<N<C>>) -> N<C> {
        sel(name, c)
    }
    pub fn sel_r(&self, name: &str, c: Vec<N<C>>) -> N<C> {
        sel_r(name, c)
    }
    pub fn parallel(&self, name: &str, s: Policy, f: Policy, c: Vec<N<C>>) -> N<C> {
        parallel(name, s, f, c)
    }
    pub fn inverter(&self, c: N<C>) -> N<C> {
        inverter(c)
    }
    pub fn succeeder(&self, c: N<C>) -> N<C> {
        succeeder(c)
    }
    pub fn failer(&self, c: N<C>) -> N<C> {
        failer(c)
    }
    pub fn repeat(&self, n: Option<u32>, c: N<C>) -> N<C> {
        repeat(n, c)
    }
    pub fn retry_until_success(&self, n: Option<u32>, c: N<C>) -> N<C> {
        retry_until_success(n, c)
    }
    pub fn cooldown(&self, secs: f32, c: N<C>) -> N<C> {
        cooldown(secs, c)
    }
    pub fn timeout(&self, secs: f32, c: N<C>) -> N<C> {
        timeout(secs, c)
    }
    pub fn guard(&self, name: &str, cond: impl FnMut(&mut Tick<C>) -> bool + 'static, c: N<C>) -> N<C> {
        guard(name, cond, c)
    }
}
