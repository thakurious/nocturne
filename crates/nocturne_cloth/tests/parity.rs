mod common;

use common::{parse, tri3};
use nocturne_cloth::weights::{History, MeshGraph, NeDoWeights, WIDTH};
use nocturne_cloth::gpu_nedo::NeDoHeroGpu;
use std::path::PathBuf;

fn asset(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join(name)
}

struct Fixture {
    n: usize,
    graph: MeshGraph,
    pinned: Vec<bool>,
    gradient: Vec<[f32; 3]>,
    history: History,
    expected_update: Vec<[f32; 3]>,
    expected_last_gradient: Vec<[f32; 3]>,
    expected_last_update: Vec<[f32; 3]>,
    expected_log_scale: [f32; 3],
}

fn load_fixture() -> Fixture {
    let text = std::fs::read_to_string(asset("parity_ref.json")).unwrap();
    let j = parse(&text).expect("parse parity_ref.json");
    let n = j.get("vertices").num() as usize;
    assert_eq!(n, 16);
    let ge: Vec<(u32, u32)> = j
        .get("graph_edges")
        .arr()
        .iter()
        .map(|e| (e.arr()[0].num() as u32, e.arr()[1].num() as u32))
        .collect();
    let graph = MeshGraph::build(&ge, n);
    let neighbors: Vec<u32> = j.get("neighbors").arr().iter().map(|v| v.num() as u32).collect();
    let row_ptr: Vec<u32> = j.get("row_ptr").arr().iter().map(|v| v.num() as u32).collect();
    assert_eq!(graph.neighbors, neighbors);
    assert_eq!(graph.row_ptr, row_ptr);
    let pinned: Vec<bool> = j.get("pinned").arr().iter().map(|v| v.bool()).collect();
    let gradient: Vec<[f32; 3]> = j.get("gradient").arr().iter().map(tri3).collect();
    let last_gradient: Vec<[f32; 3]> = j.get("last_gradient").arr().iter().map(tri3).collect();
    let last_update: Vec<[f32; 3]> = j.get("last_update").arr().iter().map(tri3).collect();
    let ls: Vec<f32> = j.get("log_scale").arr().iter().map(|v| v.num() as f32).collect();
    let expected_update: Vec<[f32; 3]> = j.get("expected_update").arr().iter().map(tri3).collect();
    let expected_last_gradient: Vec<[f32; 3]> =
        j.get("expected_last_gradient").arr().iter().map(tri3).collect();
    let expected_last_update: Vec<[f32; 3]> =
        j.get("expected_last_update").arr().iter().map(tri3).collect();
    let els: Vec<f32> = j.get("expected_log_scale").arr().iter().map(|v| v.num() as f32).collect();
    Fixture {
        n,
        graph,
        pinned,
        gradient,
        history: History {
            last_gradient,
            last_update,
            log_scale: [ls[0], ls[1], ls[2]],
        },
        expected_update,
        expected_last_gradient,
        expected_last_update,
        expected_log_scale: [els[0], els[1], els[2]],
    }
}

fn max_diff3(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let mut m = 0.0f32;
    for i in 0..a.len() {
        for c in 0..3 {
            m = m.max((a[i][c] - b[i][c]).abs());
        }
    }
    m
}

#[test]
fn pytorch_parity_cpu_nedo() {
    let weights = NeDoWeights::load(&asset("nedo_weights_v1.bin")).expect("load weights");
    assert_eq!(weights.width, WIDTH);
    assert_eq!(weights.depth, 1);
    assert_eq!(weights.flat.len(), 113_574);

    let fx = load_fixture();
    let (update, next) = weights.forward_owned(&fx.gradient, &fx.history, &fx.pinned, &fx.graph);
    let mut max_update = 0.0f32;
    let mut max_lg = 0.0f32;
    let mut max_lu = 0.0f32;
    for v in 0..fx.n {
        for c in 0..3 {
            max_update = max_update.max((update[v][c] - fx.expected_update[v][c]).abs());
            max_lg = max_lg.max((next.last_gradient[v][c] - fx.expected_last_gradient[v][c]).abs());
            max_lu = max_lu.max((next.last_update[v][c] - fx.expected_last_update[v][c]).abs());
        }
    }
    let mut max_ls = 0.0f32;
    for c in 0..3 {
        max_ls = max_ls.max((next.log_scale[c] - fx.expected_log_scale[c]).abs());
    }
    println!("CPU NeDO parity max abs diff: update={max_update:.3e} last_gradient={max_lg:.3e} last_update={max_lu:.3e} log_scale={max_ls:.3e}");
    assert!(max_update < 1e-4, "update parity diff {max_update}");
    assert!(max_lg < 1e-4, "last_gradient parity diff {max_lg}");
    assert!(max_lu < 1e-4, "last_update parity diff {max_lu}");
    assert!(max_ls < 1e-4, "log_scale parity diff {max_ls}");

    // Embedded weights must be byte-identical to the external asset.
    let embedded = NeDoWeights::embedded().unwrap();
    assert_eq!(embedded.flat, weights.flat);
}

#[test]
fn pytorch_parity_gpu_nedo_hero_fused() {
    let weights = NeDoWeights::embedded().expect("embedded weights");
    let fx = load_fixture();
    let gpu = nocturne_render::create_device(None).expect("create GPU device");
    let mut opt = NeDoHeroGpu::new_optimizer_fixture(
        &gpu.device,
        &gpu.queue,
        &weights,
        fx.n,
        &fx.graph.neighbors,
        &fx.graph.row_ptr,
        &fx.pinned,
    )
    .expect("build fixture optimizer");
    let out = opt
        .optimizer_forward(&fx.gradient, &fx.history, fx.history.log_scale, 0)
        .expect("gpu optimizer forward");
    let max_update = max_diff3(&out.update, &fx.expected_update);
    let max_lg = max_diff3(&out.raw_gradient, &fx.expected_last_gradient);
    let max_lu = max_diff3(&out.update, &fx.expected_last_update);
    let max_ls = (0..3)
        .map(|c| (out.log_scale[c] - fx.expected_log_scale[c]).abs())
        .fold(0.0f32, f32::max);
    println!("GPU NeDO Hero parity max abs diff: update={max_update:.3e} last_gradient={max_lg:.3e} last_update={max_lu:.3e} log_scale={max_ls:.3e} passes={}", opt.last_stats().passes);
    assert!(max_update < 1e-4, "WGSL update parity diff {max_update}");
    assert!(max_lg < 1e-4, "WGSL last_gradient parity diff {max_lg}");
    assert!(max_lu < 1e-4, "WGSL last_update parity diff {max_lu}");
    assert!(max_ls < 1e-4, "WGSL log_scale parity diff {max_ls}");
    assert_eq!(opt.last_stats().passes_per_iteration, 7);
    assert_eq!(gpu.errors(), 0, "wgpu validation errors");
}
