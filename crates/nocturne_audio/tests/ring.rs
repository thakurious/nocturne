use nocturne_audio::ring;

#[test]
fn spsc_ring_keeps_order_across_threads() {
    let (mut p, mut c) = ring::channel::<u64>(256);
    const N: u64 = 2_000_000;
    let t = std::thread::spawn(move || {
        let mut i = 0;
        while i < N {
            if p.push(i).is_ok() {
                i += 1;
            } else {
                std::hint::spin_loop();
            }
        }
    });
    let mut expect = 0;
    while expect < N {
        if let Some(v) = c.pop() {
            assert_eq!(v, expect, "lost or reordered");
            expect += 1;
        } else {
            std::hint::spin_loop();
        }
    }
    t.join().unwrap();
    assert!(c.pop().is_none());
}

#[test]
fn ring_drops_remaining_items_and_reports_full() {
    let (mut p, c) = ring::channel::<std::sync::Arc<u32>>(4);
    let a = std::sync::Arc::new(1u32);
    for _ in 0..4 {
        assert!(p.push(a.clone()).is_ok());
    }
    assert!(p.push(a.clone()).is_err());
    drop(c);
    drop(p);
    assert_eq!(std::sync::Arc::strong_count(&a), 1);
}
