// shadow_clear.wgsl: depth-only fullscreen triangle that writes reverse-Z far/sky depth 0.0 into the
// current viewport/scissor rect. Used by passes/shadows.rs to clear one 512x512 tile of the local
// shadow atlas in place without clearing the whole atlas.

struct ClearVsOut {
    @builtin(position) pos: vec4f,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> ClearVsOut {
    var o: ClearVsOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return o;
}

struct ClearFsOut {
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_main() -> ClearFsOut {
    var o: ClearFsOut;
    o.depth = 0.0;
    return o;
}
