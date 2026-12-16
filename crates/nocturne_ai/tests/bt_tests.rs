use glam::Vec3;
use nocturne_ai::bt::*;

#[derive(Default)]
#[allow(dead_code)]
struct W {
    guard_ok: bool,
    guard_evals: u32,
    halts: u32,
    work_ticks: u32,
    started: u32,
    finished_after: u32,
    a_ticks: u32,
    b_ticks: u32,
}

const DT: f32 = 0.1;

fn running_work(done_after: u32) -> N<W> {
    action_with_halt::<W>(
        "work",
        move |t| {
            t.ctx.work_ticks += 1;
            if t.ctx.work_ticks >= done_after {
                t.ctx.work_ticks = 0;
                Status::Success
            } else {
                Status::Running
            }
        },
        |t| {
            t.ctx.halts += 1;
            t.ctx.work_ticks = 0;
        },
    )
}

fn guard_cond() -> N<W> {
    cond::<W>("guard", |t| {
        t.ctx.guard_evals += 1;
        t.ctx.guard_ok
    })
}

fn tree(root: N<W>) -> BehaviorTree<W> {
    BehaviorTree::new(root, &BbSchema::new())
}

#[test]
fn memory_sequence_does_not_recheck_but_reactive_does() {
    // memory
    let mut w = W { guard_ok: true, ..Default::default() };
    let mut t = tree(seq("seq", vec![guard_cond(), running_work(4)]));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    w.guard_ok = false;
    assert_eq!(t.tick(&mut w, DT), Status::Running, "memory sequence ignores the failed guard");
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    assert_eq!(w.guard_evals, 1, "guard evaluated once only");
    assert_eq!(w.halts, 0);

    // reactive
    let mut w = W { guard_ok: true, ..Default::default() };
    let mut t = tree(seq_r("seq", vec![guard_cond(), running_work(4)]));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(w.guard_evals, 2, "reactive re-evaluates every tick");
    w.guard_ok = false;
    assert_eq!(t.tick(&mut w, DT), Status::Failure, "guard fails => sequence fails immediately");
    assert_eq!(w.halts, 1, "running child halted exactly once");
    assert_eq!(t.tick(&mut w, DT), Status::Failure);
    assert_eq!(w.halts, 1, "no second halt");
    assert_eq!(t.debug_trace(), "seq");
}

#[test]
fn reactive_selector_preempts_and_halts_once() {
    let mut w = W::default();
    // high priority: only when guard_ok. low priority: long work.
    let b = Build::<W>::new();
    let mut t = tree(b.sel_r("root", vec![b.seq_r("urgent", vec![guard_cond(), b.action("shoot", |t| {
        t.ctx.a_ticks += 1;
        Status::Running
    })]), running_work(100)]));
    for _ in 0..3 {
        assert_eq!(t.tick(&mut w, DT), Status::Running);
    }
    assert_eq!(t.debug_trace(), "root > work");
    w.guard_ok = true;
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(w.halts, 1, "low priority work aborted exactly once");
    assert_eq!(t.debug_trace(), "root > urgent > shoot");
    // and back: urgent loses, its running action must be halted (no on_halt hook there, but no work resumes)
    w.guard_ok = false;
    t.tick(&mut w, DT);
    assert_eq!(t.debug_trace(), "root > work");
    assert_eq!(w.halts, 1);
    // whole-tree halt
    t.halt(&mut w);
    assert_eq!(w.halts, 2);
    t.halt(&mut w);
    assert_eq!(w.halts, 2, "halt is idempotent");
    assert_eq!(t.debug_trace(), "root");
}

#[test]
fn memory_selector_resumes_running_child() {
    let mut w = W::default();
    let mut t = tree(sel("sel", vec![guard_cond(), running_work(3)]));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    w.guard_ok = true; // would succeed, but memory selector keeps the running child
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    assert_eq!(w.guard_evals, 1);
}

#[test]
fn parallel_policies() {
    let mk = |s: Policy, f: Policy| {
        parallel::<W>("par", s, f, vec![
            action("ok", |_| Status::Success),
            action("bad", |_| Status::Failure),
            action_with_halt::<W>("slow", |_| Status::Running, |t| t.ctx.halts += 1),
        ])
    };
    let mut w = W::default();
    // success on One => Success immediately, and the running child is halted
    let mut t = tree(mk(Policy::One, Policy::All));
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    assert_eq!(w.halts, 1);
    // failure on One wins when both fire
    let mut t = tree(mk(Policy::One, Policy::One));
    assert_eq!(t.tick(&mut w, DT), Status::Failure);
    // All/All with a never-finishing child keeps running
    let mut t = tree(mk(Policy::All, Policy::All));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert!(t.debug_trace().starts_with("par > [slow"), "{}", t.debug_trace());
    t.halt(&mut w);
    assert_eq!(w.halts, 3);
    // AtLeast(1) of success
    let mut t = tree(mk(Policy::AtLeast(1), Policy::AtLeast(2)));
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    // finished children are not re-ticked
    let mut w2 = W::default();
    let mut t = tree(parallel::<W>("par", Policy::All, Policy::One, vec![
        action::<W>("a", |t| {
            t.ctx.a_ticks += 1;
            Status::Success
        }),
        action::<W>("b", |t| {
            t.ctx.b_ticks += 1;
            if t.ctx.b_ticks >= 3 { Status::Success } else { Status::Running }
        }),
    ]));
    assert_eq!(t.tick(&mut w2, DT), Status::Running);
    t.tick(&mut w2, DT);
    assert_eq!(t.tick(&mut w2, DT), Status::Success);
    assert_eq!(w2.a_ticks, 1);
}

#[test]
fn decorators_timing() {
    // Cooldown 1.0 s: succeed, then fail until 1.0 s of tree time passed
    let mut w = W::default();
    let mut t = tree(cooldown(1.0, action("do", |_| Status::Success)));
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    let mut fails = 0;
    loop {
        match t.tick(&mut w, DT) {
            Status::Failure => fails += 1,
            Status::Success => break,
            _ => unreachable!(),
        }
        assert!(fails < 20);
    }
    assert!((9..=10).contains(&fails), "cooldown blocked {fails} ticks");

    // Timeout 0.5 s on a forever-running child: Failure after ~0.5 s, child halted once
    let mut w = W::default();
    let mut t = tree(timeout(0.5, action_with_halt::<W>("forever", |_| Status::Running, |t| t.ctx.halts += 1)));
    let mut n = 0;
    while t.tick(&mut w, DT) == Status::Running {
        n += 1;
        assert!(n < 20);
    }
    assert_eq!(t.last_status(), Status::Failure);
    assert!((4..=6).contains(&n), "timeout after {n} running ticks");
    assert_eq!(w.halts, 1);

    // Repeat 3 times
    let mut w = W::default();
    let mut t = tree(repeat(Some(3), action::<W>("inc", |t| {
        t.ctx.a_ticks += 1;
        Status::Success
    })));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    assert_eq!(w.a_ticks, 3);
    // Repeat aborts on failure
    let mut t = tree(repeat(None, action::<W>("f", |t| {
        t.ctx.b_ticks += 1;
        if t.ctx.b_ticks == 2 { Status::Failure } else { Status::Success }
    })));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Failure);

    // Retry up to 3: succeeds on the 3rd attempt
    let mut w = W::default();
    let mut t = tree(retry_until_success(Some(3), action::<W>("flaky", |t| {
        t.ctx.a_ticks += 1;
        if t.ctx.a_ticks == 3 { Status::Success } else { Status::Failure }
    })));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    // ...and gives up after 2 attempts
    let mut w = W::default();
    let mut t = tree(retry_until_success(Some(2), action("never", |_| Status::Failure)));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.tick(&mut w, DT), Status::Failure);

    // Wait 0.5 s
    let mut t = tree(wait("w", 0.5));
    let mut n = 0;
    while t.tick(&mut w, DT) == Status::Running {
        n += 1;
    }
    assert!((4..=6).contains(&n), "{n}");

    // Inverter / succeeder / failer
    let mut t = tree(inverter(action("f", |_| Status::Failure)));
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    let mut t = tree(succeeder(action("f", |_| Status::Failure)));
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    let mut t = tree(failer(action("s", |_| Status::Success)));
    assert_eq!(t.tick(&mut w, DT), Status::Failure);
}

#[test]
fn guard_decorator_aborts_child() {
    let mut w = W { guard_ok: true, ..Default::default() };
    let mut t = tree(seq("memory", vec![guard("alive", |t| t.ctx.guard_ok, running_work(50))]));
    assert_eq!(t.tick(&mut w, DT), Status::Running);
    assert_eq!(t.debug_trace(), "memory > alive > work");
    w.guard_ok = false;
    assert_eq!(t.tick(&mut w, DT), Status::Failure);
    assert_eq!(w.halts, 1);
}

#[test]
fn blackboard_typed() {
    let mut schema = BbSchema::new();
    let k_hp = schema.define::<f32>("hp");
    let k_target = schema.define::<u64>("target");
    let k_pos = schema.define::<Vec3>("last_known");
    let k_alert = schema.define::<bool>("alert");
    let k_n = schema.define::<i32>("count");
    assert_eq!(schema.define::<f32>("hp").index(), k_hp.index(), "interned");
    let mut bb = Blackboard::new(&schema);
    assert_eq!(bb.get(k_hp), None);
    bb.set(k_hp, 42.5);
    bb.set(k_target, 7u64);
    bb.set(k_pos, Vec3::new(1.0, 2.0, 3.0));
    bb.set(k_alert, true);
    bb.set(k_n, -3);
    assert_eq!(bb.get(k_hp), Some(42.5));
    assert_eq!(bb.get(k_target), Some(7));
    assert_eq!(bb.get(k_pos), Some(Vec3::new(1.0, 2.0, 3.0)));
    assert_eq!(bb.get_or(k_alert, false), true);
    assert_eq!(bb.get(k_n), Some(-3));
    bb.unset(k_hp);
    assert!(!bb.has(k_hp));
    assert_eq!(bb.get_or(k_hp, 1.0), 1.0);

    // used from inside a tree
    let mut w = W::default();
    let mut t = BehaviorTree::new(seq("s", vec![
        action::<W>("set", move |t| {
            t.bb.set(k_n, t.bb.get_or(k_n, 0) + 1);
            Status::Success
        }),
        cond("check", move |t| t.bb.get(k_n) == Some(1)),
    ]), &schema);
    assert_eq!(t.tick(&mut w, DT), Status::Success);
    assert_eq!(t.bb.get(k_n), Some(1));
}

#[test]
fn debug_trace_names_the_running_path() {
    let mut w = W::default();
    let mut t = tree(sel_r("Root", vec![
        seq_r("Combat", vec![guard_cond(), action("Strafe", |_| Status::Running)]),
        seq("Patrol", vec![action("PickPoint", |_| Status::Success), timeout(10.0, action("Walk", |_| Status::Running))]),
    ]));
    t.tick(&mut w, DT);
    assert_eq!(t.debug_trace(), "Root > Patrol > Timeout > Walk");
    w.guard_ok = true;
    t.tick(&mut w, DT);
    assert_eq!(t.debug_trace(), "Root > Combat > Strafe");
}
