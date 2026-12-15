//! Budgeted path request queue: many agents submit requests, the queue spends a fixed number of node
//! expansions (and at most K finished requests) per tick, and results are collected by ticket.
//! Budgets are node counts, never wall-clock, so behaviour is deterministic.

use super::{NavGrid, PathSearch, SearchStatus};
use glam::Vec3;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ticket(pub u32);

#[derive(Clone, Debug)]
pub struct PathRequest {
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
}

#[derive(Clone, Debug)]
pub struct PathResult {
    pub ticket: Ticket,
    pub found: bool,
    pub path: Vec<Vec3>,
}

pub struct PathQueue {
    pending: VecDeque<(Ticket, PathRequest)>,
    active: Option<(Ticket, PathRequest)>,
    search: PathSearch,
    done: Vec<PathResult>,
    next: u32,
    /// Node expansions spent per `tick` (A* node ~ 100-200 ns; 20_000 ~ 3 ms worst case).
    pub node_budget: u32,
    /// Max requests *started* per tick.
    pub max_requests_per_tick: u32,
    pub restarts: u32,
}

impl PathQueue {
    pub fn new(node_budget: u32, max_requests_per_tick: u32) -> Self {
        Self {
            pending: VecDeque::new(),
            active: None,
            search: PathSearch::new(),
            done: Vec::new(),
            next: 1,
            node_budget,
            max_requests_per_tick,
            restarts: 0,
        }
    }

    pub fn request(&mut self, req: PathRequest) -> Ticket {
        let t = Ticket(self.next);
        self.next += 1;
        self.pending.push_back((t, req));
        t
    }

    pub fn cancel(&mut self, t: Ticket) {
        self.pending.retain(|(k, _)| *k != t);
        if self.active.as_ref().map_or(false, |(k, _)| *k == t) {
            self.active = None;
        }
        self.done.retain(|r| r.ticket != t);
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len() + self.active.is_some() as usize
    }

    /// Spend this tick's budget. Finished results are kept until `take`/`drain`.
    pub fn tick(&mut self, nav: &NavGrid) {
        let mut budget = self.node_budget;
        let mut started = 0;
        loop {
            if self.active.is_none() {
                if started >= self.max_requests_per_tick {
                    break;
                }
                let Some((t, r)) = self.pending.pop_front() else { break };
                started += 1;
                self.search.begin(nav, r.from, r.to, r.radius);
                self.active = Some((t, r));
            }
            let (t, r) = self.active.clone().unwrap();
            if self.search.status() == SearchStatus::Searching && self.search.grid_version != nav.version() {
                // grid changed mid-search: restart rather than return a stale path
                self.restarts += 1;
                self.search.begin(nav, r.from, r.to, r.radius);
            }
            let before = self.search.expanded;
            let st = self.search.step(nav, budget.max(1));
            budget = budget.saturating_sub((self.search.expanded - before).max(1));
            match st {
                SearchStatus::Searching => break,
                SearchStatus::Found => {
                    let mut p = Vec::new();
                    self.search.extract(nav, &mut p, true);
                    self.done.push(PathResult { ticket: t, found: true, path: p });
                    self.active = None;
                }
                _ => {
                    self.done.push(PathResult { ticket: t, found: false, path: Vec::new() });
                    self.active = None;
                }
            }
            if budget == 0 {
                break;
            }
        }
    }

    /// Remove and return the result for a ticket, if finished.
    pub fn take(&mut self, t: Ticket) -> Option<PathResult> {
        let i = self.done.iter().position(|r| r.ticket == t)?;
        Some(self.done.swap_remove(i))
    }

    pub fn drain(&mut self) -> std::vec::Drain<'_, PathResult> {
        self.done.drain(..)
    }
}
