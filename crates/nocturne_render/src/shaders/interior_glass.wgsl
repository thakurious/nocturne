// interior_glass.wgsl: reflective architectural curtain-wall / window glass with analytical
// 3D ray-box interior parallax rooms behind dark tinted glass and crisp structural mullions.
// Technique: Joost van Dongen / Cyberpunk 2077 / Spider-Man Interior Mapping + Schlick Fresnel.
// Requires: common.wgsl, lighting_bindings.wgsl, surface.wgsl, pbr.wgsl, sky_model.wgsl,
//           shadow_sampling.wgsl, local_lights.wgsl, ambient.wgsl, lib/hash_noise.wgsl.
// All derivatives are passed in from uniform control flow in forward.wgsl so branching on
// MaterialKind::InteriorGlass (m.ids.y == 2u) is 100% legal WGSL with zero cost on Standard/Terrain.

const IG_GLASS_F0: f32 = 0.05;

// Softly anti-aliased axis-aligned rectangle mask in [0, 1].
fn ig_rect_mask(p: vec2f, lo: vec2f, hi: vec2f, edge: f32) -> f32 {
    let e = max(edge, 1e-4);
    let sx = smoothstep(lo.x - e, lo.x + e, p.x) * (1.0 - smoothstep(hi.x - e, hi.x + e, p.x));
    let sy = smoothstep(lo.y - e, lo.y + e, p.y) * (1.0 - smoothstep(hi.y - e, hi.y + e, p.y));
    return sx * sy;
}

struct IgRoomResult {
    albedo: vec3f,        // room surface base reflectance
    shade: f32,           // interior illumination shading factor (gradient + corner AO)
    fixture_emit: vec3f,  // self-luminous ceiling troffers / workstation screens / lamps
    depth01: f32,         // normalized hit depth z / room_depth in [0, 1]
}

// Analytical 3D ray-box intersection and procedural interior room shading inside [0,1]x[0,1]x[0,depth].
fn ig_trace_room(
    pane_uv: vec2f,
    ray_dir: vec3f, // (dot(-V, T), dot(-V, B_up), dot(V, N) > 0)
    depth: f32,
    light_col: vec3f,
    is_lit: bool,
    h_a: vec3f,
    h_b: vec3f,
    aa_px: f32,
) -> IgRoomResult {
    let srx = select(ray_dir.x, 1e-6, abs(ray_dir.x) < 1e-6);
    let sry = select(ray_dir.y, 1e-6, abs(ray_dir.y) < 1e-6);
    let srz = max(ray_dir.z, 1e-4);

    let tx = select(-pane_uv.x / srx, (1.0 - pane_uv.x) / srx, srx > 0.0);
    let ty = select(-pane_uv.y / sry, (1.0 - pane_uv.y) / sry, sry > 0.0);
    let tz = depth / srz;

    let t_hit = min(tz, min(tx, ty));
    let hit_p = vec3f(
        clamp(pane_uv.x + srx * t_hit, 0.0, 1.0),
        clamp(pane_uv.y + sry * t_hit, 0.0, 1.0),
        clamp(srz * t_hit, 0.0, depth),
    );
    let z01 = clamp(hit_p.z / max(depth, 1e-4), 0.0, 1.0);

    let is_back = tz <= tx && tz <= ty;
    let is_ceil = !is_back && ty <= tx && sry > 0.0;
    let is_floor = !is_back && ty <= tx && sry <= 0.0;

    // Room surface tint variation (subtle warm drywall vs cool architectural concrete).
    let warm_room = h_a.y < 0.42 || (h_a.y >= 0.72 && h_a.y < 0.90);
    let wall_base = select(vec3f(0.56, 0.60, 0.66), vec3f(0.68, 0.62, 0.54), warm_room);
    let ceil_base = select(vec3f(0.66, 0.70, 0.74), vec3f(0.74, 0.70, 0.65), warm_room);
    let floor_base = select(vec3f(0.24, 0.26, 0.30), vec3f(0.32, 0.24, 0.18), warm_room);
    let wood_dark = vec3f(0.16, 0.12, 0.09);
    let slate_dark = vec3f(0.13, 0.15, 0.19);
    let furn_col = select(slate_dark, wood_dark, warm_room);

    // Distance from ceiling light center (0.5, 0.98, 0.46 * depth) for smooth physical falloff.
    let lamp_pos = vec3f(0.5, 0.98, 0.46 * depth);
    let to_lamp = hit_p - lamp_pos;
    let lamp_dist2 = dot(to_lamp, to_lamp);
    let lamp_falloff = 1.0 / (0.42 + 1.15 * lamp_dist2);

    let edge_aa = clamp(aa_px * 1.25, 0.004, 0.045);

    var out: IgRoomResult;
    out.depth01 = z01;
    out.fixture_emit = vec3f(0.0);

    if (is_ceil) {
        let cu = vec2f(hit_p.x, z01);
        let dx = min(hit_p.x, 1.0 - hit_p.x);
        let dz = min(z01, 1.0 - z01);
        let corner_ao = (0.58 + 0.42 * smoothstep(0.0, 0.16, dx)) * (0.62 + 0.38 * smoothstep(0.0, 0.16, dz));

        // Subtle acoustic ceiling grid lines (2x2 panels).
        let gx = abs(fract(cu.x * 2.0) - 0.5);
        let gz = abs(fract(cu.y * 2.0) - 0.5);
        let grid_line = max(smoothstep(0.475, 0.495, gx), smoothstep(0.475, 0.495, gz));
        var col = ceil_base * (1.0 - 0.16 * grid_line);

        // Recessed ceiling light troffers (two parallel LED strips or centered light box).
        var troffer = 0.0;
        if (h_b.y < 0.52) {
            let strip_l = ig_rect_mask(cu, vec2f(0.17, 0.22), vec2f(0.34, 0.78), edge_aa);
            let strip_r = ig_rect_mask(cu, vec2f(0.66, 0.22), vec2f(0.83, 0.78), edge_aa);
            troffer = max(strip_l, strip_r);
        } else {
            troffer = ig_rect_mask(cu, vec2f(0.24, 0.32), vec2f(0.76, 0.66), edge_aa);
        }
        // Soft housing bezel around troffer.
        let halo = exp(-dot(cu - vec2f(0.5, 0.48), cu - vec2f(0.5, 0.48)) * 5.2);
        col = mix(col, vec3f(0.88, 0.90, 0.94), troffer * 0.5);
        out.albedo = col;
        out.shade = corner_ao * (0.48 + 0.42 * halo);
        if (is_lit) {
            out.fixture_emit = light_col * (troffer * 2.55);
        }
        return out;
    }

    if (is_floor) {
        let fu = vec2f(hit_p.x, z01);
        let dx = min(hit_p.x, 1.0 - hit_p.x);
        let dz = min(z01, 1.0 - z01);
        let corner_ao = (0.50 + 0.50 * smoothstep(0.0, 0.18, dx)) * (0.52 + 0.48 * smoothstep(0.0, 0.18, dz));

        // Clean architectural flooring bands (wood planks or carpet tiles).
        let plank = 0.92 + 0.08 * sin(fu.x * 24.0 + floor(fu.y * 5.0) * 1.7);
        let rug = ig_rect_mask(fu, vec2f(0.18, 0.26), vec2f(0.82, 0.78), edge_aa * 1.5);
        let rug_col = select(vec3f(0.19, 0.21, 0.26), vec3f(0.36, 0.26, 0.21), warm_room);
        var col = mix(floor_base * plank, rug_col, rug * 0.55);
        // Subtle furniture floor shadow near back wall.
        let back_shadow = 1.0 - 0.32 * smoothstep(0.68, 0.96, z01);
        let pool = exp(-dot(fu - vec2f(0.5, 0.46), fu - vec2f(0.5, 0.46)) * 3.8);
        out.albedo = col;
        out.shade = corner_ao * back_shadow * (0.42 + 0.62 * pool * lamp_falloff);
        return out;
    }

    if (is_back) {
        let bu = vec2f(hit_p.x, hit_p.y);
        let dx = min(bu.x, 1.0 - bu.x);
        let dy = min(bu.y, 1.0 - bu.y);
        let corner_ao = (0.54 + 0.46 * smoothstep(0.0, 0.18, dx)) * (0.58 + 0.42 * smoothstep(0.0, 0.16, dy));
        // Natural top-to-bottom illumination from ceiling fixture + floor bounce.
        let vert_grad = 0.52 + 0.54 * smoothstep(0.05, 0.90, bu.y) * (0.65 + 0.35 * (1.0 - abs(bu.x - 0.5) * 1.6));
        var col = wall_base;

        // Crisp architectural baseboard and upper ceiling cove trim.
        let baseboard = 1.0 - smoothstep(0.055 - edge_aa, 0.065 + edge_aa, bu.y);
        let crown = smoothstep(0.935 - edge_aa, 0.950 + edge_aa, bu.y);
        col = mix(col, furn_col * 0.85, baseboard * 0.75);
        col *= (1.0 - 0.25 * crown);

        // 4 clean architectural interior furniture / partition silhouettes (zero noise static).
        let room_layout = u32(floor(h_b.y * 4.0)) % 4u;
        if (room_layout == 0u) {
            // Executive office: tall bookshelf on left + desk + glowing monitor on right.
            let shelf_outer = ig_rect_mask(bu, vec2f(0.08, 0.06), vec2f(0.39, 0.80), edge_aa);
            let shelf_inner = ig_rect_mask(bu, vec2f(0.105, 0.09), vec2f(0.365, 0.77), edge_aa);
            let shelf_bars = smoothstep(0.84, 0.94, fract((bu.y - 0.09) * 5.88));
            let book_band = step(0.18, fract(bu.x * 23.0 + floor(bu.y * 6.0) * 0.37));
            let shelf_fill = mix(furn_col * 0.65, wall_base * 0.52, book_band * 0.45);
            let shelf_col = mix(furn_col * 0.85, mix(shelf_fill, furn_col * 0.7, shelf_bars), shelf_inner);
            col = mix(col, shelf_col, shelf_outer * 0.92);

            let desk = ig_rect_mask(bu, vec2f(0.46, 0.06), vec2f(0.91, 0.31), edge_aa);
            col = mix(col, furn_col * 0.9, desk * 0.90);

            let mon_bezel = ig_rect_mask(bu, vec2f(0.57, 0.33), vec2f(0.80, 0.50), edge_aa);
            let mon_screen = ig_rect_mask(bu, vec2f(0.585, 0.345), vec2f(0.785, 0.485), edge_aa);
            col = mix(col, vec3f(0.06, 0.07, 0.09), mon_bezel * 0.95);
            if (is_lit) {
                let scr_col = mix(vec3f(0.36, 0.78, 1.0), vec3f(0.95, 0.86, 0.72), step(0.5, h_a.z));
                out.fixture_emit += scr_col * (mon_screen * 1.35);
            }
        } else if (room_layout == 1u) {
            // Apartment: sofa/console + framed artwork + warm floor lamp glow.
            let sofa = ig_rect_mask(bu, vec2f(0.15, 0.06), vec2f(0.80, 0.29), edge_aa);
            let cushion_split = smoothstep(0.46, 0.50, abs(fract((bu.x - 0.15) * 3.07) - 0.5));
            col = mix(col, furn_col * (1.08 - 0.18 * cushion_split), sofa * 0.92);

            let art_frame = ig_rect_mask(bu, vec2f(0.28, 0.46), vec2f(0.68, 0.76), edge_aa);
            let art_canvas = ig_rect_mask(bu, vec2f(0.305, 0.485), vec2f(0.655, 0.735), edge_aa);
            let art_tone = mix(vec3f(0.42, 0.30, 0.24), vec3f(0.26, 0.38, 0.48), smoothstep(0.48, 0.72, bu.y));
            col = mix(col, mix(furn_col * 0.72, art_tone, art_canvas), art_frame * 0.92);

            let lamp_pole = ig_rect_mask(bu, vec2f(0.855, 0.06), vec2f(0.875, 0.48), edge_aa);
            let lamp_shade = ig_rect_mask(bu, vec2f(0.81, 0.47), vec2f(0.92, 0.60), edge_aa);
            col = mix(col, vec3f(0.10, 0.10, 0.11), lamp_pole * 0.90);
            col = mix(col, vec3f(0.85, 0.72, 0.52), lamp_shade * 0.85);
            if (is_lit) {
                let d_lamp = length(bu - vec2f(0.865, 0.535));
                out.fixture_emit += vec3f(1.0, 0.64, 0.30) * (lamp_shade * 1.9 + exp(-d_lamp * 7.5) * 0.45);
            }
        } else if (room_layout == 2u) {
            // Corporate conference room: wall display / whiteboard + long table silhouette.
            let board_frame = ig_rect_mask(bu, vec2f(0.18, 0.38), vec2f(0.82, 0.76), edge_aa);
            let board_inner = ig_rect_mask(bu, vec2f(0.20, 0.40), vec2f(0.80, 0.74), edge_aa);
            let divider = ig_rect_mask(bu, vec2f(0.492, 0.40), vec2f(0.508, 0.74), edge_aa);
            let board_col = mix(vec3f(0.14, 0.16, 0.20), vec3f(0.76, 0.79, 0.83), board_inner);
            col = mix(col, mix(board_col, vec3f(0.20, 0.22, 0.26), divider), board_frame * 0.88);

            let table = ig_rect_mask(bu, vec2f(0.10, 0.06), vec2f(0.90, 0.26), edge_aa);
            col = mix(col, furn_col * 0.85, table * 0.92);
        } else {
            // Studio / tech office: structural concrete pillar + dual workstation monitors.
            let pillar = ig_rect_mask(bu, vec2f(0.74, 0.06), vec2f(0.94, 0.95), edge_aa);
            col = mix(col, vec3f(0.24, 0.26, 0.30), pillar * 0.88);

            let desk = ig_rect_mask(bu, vec2f(0.08, 0.06), vec2f(0.68, 0.30), edge_aa);
            col = mix(col, furn_col * 0.85, desk * 0.92);

            let m1_b = ig_rect_mask(bu, vec2f(0.14, 0.32), vec2f(0.36, 0.49), edge_aa);
            let m1_s = ig_rect_mask(bu, vec2f(0.155, 0.335), vec2f(0.345, 0.475), edge_aa);
            let m2_b = ig_rect_mask(bu, vec2f(0.40, 0.32), vec2f(0.62, 0.49), edge_aa);
            let m2_s = ig_rect_mask(bu, vec2f(0.415, 0.335), vec2f(0.605, 0.475), edge_aa);
            col = mix(col, vec3f(0.05, 0.06, 0.08), max(m1_b, m2_b) * 0.95);
            if (is_lit) {
                out.fixture_emit += vec3f(0.28, 0.86, 1.0) * (m1_s * 1.45);
                out.fixture_emit += vec3f(0.96, 0.66, 0.34) * (m2_s * 1.25);
            }
        }

        out.albedo = col;
        out.shade = corner_ao * vert_grad * (0.72 + 0.36 * lamp_falloff);
        return out;
    }

    // Left or Right side wall: distinct plane shading (0.72x) so 3D room corners pop immediately!
    let su = vec2f(z01, hit_p.y);
    let dy = min(su.y, 1.0 - su.y);
    let dz = min(z01, 1.0 - z01);
    let corner_ao = (0.50 + 0.50 * smoothstep(0.0, 0.16, dy)) * (0.54 + 0.46 * smoothstep(0.0, 0.18, dz));
    let vert_grad = 0.48 + 0.52 * smoothstep(0.05, 0.92, su.y);
    var col = wall_base * 0.84;

    let baseboard = 1.0 - smoothstep(0.055 - edge_aa, 0.065 + edge_aa, su.y);
    col = mix(col, furn_col * 0.82, baseboard * 0.78);

    // Subtle interior doorway / architectural wall panel along the side wall for crisp depth parallax.
    let door_frame = ig_rect_mask(su, vec2f(0.32, 0.06), vec2f(0.66, 0.82), edge_aa);
    let door_inner = ig_rect_mask(su, vec2f(0.35, 0.06), vec2f(0.63, 0.79), edge_aa);
    let has_door = select(h_b.z > 0.45, h_b.z <= 0.45, srx > 0.0);
    if (has_door) {
        let door_col = mix(furn_col * 0.80, wall_base * 0.62, door_inner);
        col = mix(col, door_col, door_frame * 0.68);
    } else {
        // Horizontal architectural dado rail & framed wall panel.
        let panel = ig_rect_mask(su, vec2f(0.24, 0.42), vec2f(0.76, 0.74), edge_aa);
        col = mix(col, wall_base * 0.72, panel * 0.45);
    }

    out.albedo = col;
    out.shade = 0.74 * corner_ao * vert_grad * (0.72 + 0.36 * lamp_falloff);
    return out;
}

// Entry point called from forward.wgsl when Material.ids.y == 2u (MaterialKind::InteriorGlass).
fn eval_interior_glass(
    m: Material,
    world_pos: vec3f,
    ng: vec3f,
    tangent_in: vec4f,
    uv: vec2f,
    ddx_p: vec3f,
    ddy_p: vec3f,
    duvdx: vec2f,
    duvdy: vec2f,
    frag_pos: vec4f,
    inst_tint: vec3f,
    inst_emissive: f32,
    inst_flags: u32,
    inst_batch: u32,
    inst_origin: vec3f,
) -> vec4f {
    let dbg = G.params.y;
    if (dbg == DEBUG_BATCH) {
        return vec4f(hash_color(inst_batch), 1.0);
    }

    let room_depth = clamp(bitcast<f32>(m.terrain.x), 0.15, 4.0);
    let lit_ratio = clamp(bitcast<f32>(m.terrain.y), 0.0, 1.0);
    let mullion_w = clamp(bitcast<f32>(m.terrain.z), 0.0, 0.35);
    let uv_scale = select(m.params.z, 1.0, m.params.z <= 0.0);

    let uv_scaled = uv * uv_scale;
    let cell_id = floor(uv_scaled);
    let cell_uv = fract(uv_scaled);
    let cell_fw = max(abs(duvdx) + abs(duvdy), vec2f(1e-4)) * uv_scale;

    // Build orthonormal tangent frame (T, B_up, ng) aligned with increasing u and world UP.
    let det = duvdx.x * duvdy.y - duvdx.y * duvdy.x;
    let has_uv_deriv = abs(det) > 1e-10;
    var dp_du = vec3f(0.0);
    var dp_dv = vec3f(0.0);
    if (has_uv_deriv) {
        let inv_det = 1.0 / det;
        dp_du = (ddx_p * duvdy.y - ddy_p * duvdx.y) * inv_det;
        dp_dv = (ddy_p * duvdx.x - ddx_p * duvdy.x) * inv_det;
    }

    let t_proj = tangent_in.xyz - ng * dot(tangent_in.xyz, ng);
    var T: vec3f;
    var B: vec3f;
    if (length(t_proj) > 1e-4) {
        T = normalize(t_proj);
        let b_sign = select(1.0, tangent_in.w, abs(tangent_in.w) > 0.5);
        B = normalize(cross(ng, T) * b_sign);
        if (has_uv_deriv) {
            if (dot(dp_du, T) < 0.0) { T = -T; }
            if (dot(dp_dv, B) < 0.0) { B = -B; }
        }
    } else if (has_uv_deriv) {
        let tu = dp_du - ng * dot(dp_du, ng);
        let bv = dp_dv - ng * dot(dp_dv, ng);
        let up_ref = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(ng.y) > 0.95);
        T = select(normalize(cross(up_ref, ng)), normalize(tu), length(tu) > 1e-5);
        B = select(normalize(cross(ng, T)), normalize(bv), length(bv) > 1e-5);
    } else {
        let up_ref = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(ng.y) > 0.95);
        T = normalize(cross(up_ref, ng));
        B = normalize(cross(ng, T));
    }

    // Support both bottom-up architectural UVs (v=0 floor, v=1 ceiling) and top-down glTF UVs (v=0 ceiling).
    let v_down = B.y < -0.15;
    let B_up = select(B, -B, v_down);
    let cell_y_up = select(cell_uv.y, 1.0 - cell_uv.y, v_down);

    // Structural curtain-wall mullions, wider horizontal spandrel floor slabs, and subtle mid-pane transom bar.
    let mw_x = mullion_w;
    let mw_y = mullion_w * 1.4;
    let span_x = max(1.0 - 2.0 * mw_x, 0.05);
    let span_y = max(1.0 - 2.0 * mw_y, 0.05);
    let pane_x = clamp((cell_uv.x - mw_x) / span_x, 0.0, 1.0);
    let pane_y = clamp((cell_y_up - mw_y) / span_y, 0.0, 1.0);

    let in_spandrel = cell_y_up < mw_y || cell_y_up > 1.0 - mw_y;
    let in_vert_mullion = cell_uv.x < mw_x || cell_uv.x > 1.0 - mw_x;
    let transom_hw = mw_x * 0.22;
    let in_transom = (mw_x > 0.015) && (abs(pane_y - 0.72) < transom_hw);
    let is_mullion = in_spandrel || in_vert_mullion || in_transom;

    // Shared lighting hook globals & view vectors.
    LIGHT_FRAG = frag_pos;
    LIGHT_WORLD = vec4f(world_pos, 1.0);
    let v = normalize(G.camera_pos.xyz - world_pos);
    let view_depth = dot(world_pos - G.camera_pos.xyz, G.camera_fwd.xyz);
    let uv_screen = frag_pos.xy * G.render_size.zw;
    let ao_ss = textureSampleLevel(ao_tex, lin_samp, uv_screen, 0.0).a;
    let sun_l = G.sun_dir.xyz;
    var sun_vis = sun_shadow(world_pos, ng, view_depth);
    if (sun_vis > 0.01 && (inst_flags & FLAG_VIEWMODEL) == 0u) {
        sun_vis *= contact_shadow(world_pos, ng, view_depth);
    }

    // ---- Structural Mullion & Spandrel Frame: real PBR brushed dark architectural aluminum/concrete ----
    if (is_mullion) {
        var frame_n = ng;
        // Subtle extruded bevel catchlight along inner mullion edges.
        let bevel_w = max(mw_x * 0.22, 0.008);
        if (in_spandrel) {
            let edge_d = select(cell_y_up - (1.0 - mw_y), mw_y - cell_y_up, cell_y_up < 0.5);
            let bev = 1.0 - smoothstep(0.0, bevel_w, edge_d);
            let dir_y = select(-1.0, 1.0, cell_y_up < 0.5);
            frame_n = normalize(ng + B_up * (dir_y * bev * 0.16));
        } else if (in_vert_mullion) {
            let edge_d = select(cell_uv.x - (1.0 - mw_x), mw_x - cell_uv.x, cell_uv.x < 0.5);
            let bev = 1.0 - smoothstep(0.0, bevel_w, edge_d);
            let dir_x = select(-1.0, 1.0, cell_uv.x < 0.5);
            frame_n = normalize(ng + T * (dir_x * bev * 0.16));
        } else {
            let dir_y = select(1.0, -1.0, pane_y < 0.72);
            let bev = smoothstep(0.0, max(transom_hw, 1e-4), abs(pane_y - 0.72));
            frame_n = normalize(ng + B_up * (dir_y * bev * 0.14));
        }

        // Subtle brushed anodized aluminum micro-variation (pure ALU).
        let brush = 0.94 + 0.06 * sin(cell_uv.x * 110.0 + cell_y_up * 18.0);
        let base_mullion = select(vec3f(0.052, 0.060, 0.076), vec3f(0.038, 0.044, 0.056), in_spandrel);
        let frame_albedo = base_mullion * brush * inst_tint;
        let frame_metal = select(0.48, 0.34, in_spandrel);
        let frame_rough = select(0.40, 0.48, in_spandrel);

        if (dbg == DEBUG_ALBEDO) { return vec4f(frame_albedo, 1.0); }
        if (dbg == DEBUG_NORMALS) { return vec4f(frame_n * 0.5 + 0.5, 1.0); }
        if (dbg == DEBUG_ROUGHNESS) { return vec4f(vec3f(frame_rough), 1.0); }
        if (dbg == DEBUG_METALLIC) { return vec4f(vec3f(frame_metal), 1.0); }
        if ((inst_flags & FLAG_UNLIT) != 0u) {
            return vec4f(max(frame_albedo * m.emissive.rgb * inst_emissive, vec3f(0.0)) * G.exposure.x, 1.0);
        }

        let s = make_surface(frame_albedo, frame_rough, frame_metal, ao_ss, ng, max(dot(frame_n, v), 1e-3));
        let direct = brdf_cos(frame_n, v, sun_l, s) * G.sun_illum.xyz * sun_vis;
        let local = eval_local_lights(world_pos, frame_n, v, s);
        let ambient = ambient_light(frame_n, v, s, ao_ss);

        if (dbg >= DEBUG_SUN_SHADOW) {
            if (dbg == DEBUG_SUN_SHADOW) { return vec4f(vec3f(sun_vis) * mix(vec3f(1.0), shadow_layer_tint(world_pos, ng), 0.35), 1.0); }
            if (dbg == DEBUG_LIGHT_COUNT) {
                let c = f32(cluster_light_count(world_pos));
                return vec4f(clamp(c / 12.0, 0.0, 1.0), clamp(1.0 - abs(c - 4.0) / 6.0, 0.0, 1.0), clamp(1.0 - c / 4.0, 0.0, 1.0), 1.0);
            }
            if (dbg == DEBUG_DIRECT_ONLY) { return vec4f(max(direct, vec3f(0.0)) * G.exposure.x, 1.0); }
            if (dbg == DEBUG_AMBIENT_ONLY) { return vec4f(max(ambient, vec3f(0.0)) * G.exposure.x, 1.0); }
            if (dbg == DEBUG_LOCAL_ONLY) { return vec4f(max(local, vec3f(0.0)) * G.exposure.x, 1.0); }
        }

        var flash_light = vec3f(0.0);
        let flash = clamp(G.weather2.y, 0.0, 1.0);
        if (flash > 0.001) {
            let flash_dir = normalize(vec3f(-0.30, 0.82, 0.35));
            let flash_illum = vec3f(0.62, 0.76, 1.0) * (0.68 / max(G.exposure.x, 1e-4));
            flash_light = brdf_cos(frame_n, v, flash_dir, s) * flash_illum * flash + ambient * (0.9 * flash);
        }
        let lo = direct + local + ambient + flash_light;
        return vec4f(max(lo, vec3f(0.0)) * G.exposure.x, 1.0);
    }

    // ---- Recessed Glass Pane: 3D Ray-Box Interior Mapping + Schlick Fresnel Reflection ----
    // Per-room deterministic hash from (cell_id, quantized instance anchor + face orientation).
    let face_id = floor(ng * 1.5 + vec3f(0.5));
    let world_anchor = floor(inst_origin * 0.5 + vec3f(0.25)) + face_id * vec3f(17.0, 29.0, 43.0);
    let seed_z_a = world_anchor.x * 13.0 + world_anchor.y * 7.0 + world_anchor.z * 3.0;
    let seed_z_b = world_anchor.z * 19.0 + world_anchor.x * 5.0 + 11.0;
    let h_a = std_hash33(vec3f(cell_id.x, cell_id.y, seed_z_a));
    let h_b = std_hash33(vec3f(cell_id.x + 137.0, cell_id.y + 251.0, seed_z_b));

    let is_lit = h_a.x < lit_ratio;
    let depth = room_depth * mix(0.88, 1.14, h_a.z);

    // Varied realistic interior light temperatures for lit rooms.
    var light_col = vec3f(1.00, 0.68, 0.36); // warm tungsten apartment
    if (h_a.y >= 0.42 && h_a.y < 0.72) {
        light_col = vec3f(0.72, 0.88, 1.00); // cool corporate fluorescent
    } else if (h_a.y >= 0.72 && h_a.y < 0.90) {
        light_col = vec3f(1.00, 0.56, 0.28); // warm amber office
    } else if (h_a.y >= 0.90) {
        light_col = vec3f(0.32, 0.86, 1.00); // subtle cyber-cyan/teal monitor studio
    }
    let room_bright = mix(0.72, 1.28, fract(h_a.z * 7.13));

    // Project view ray into room tangent space (ray travels INTO the room along -ng).
    let ray_in_w = -v;
    let ray_t = vec3f(dot(ray_in_w, T), dot(ray_in_w, B_up), max(dot(v, ng), 1e-4));
    let aa_px = max(cell_fw.x / span_x, cell_fw.y / span_y);

    let room = ig_trace_room(vec2f(pane_x, pane_y), ray_t, depth, light_col, is_lit, h_a, h_b, aa_px);

    // Exposure-balanced scene-linear interior radiance (kilonits) so lit windows glow richly at night
    // without blowing out to solid white, and dark rooms stay deep cool slate-indigo (0.02..0.06).
    let nom_exp = 1000.0 / (1.2 * exp2(G.exposure.z));
    let inv_nom_exp = 1.0 / max(nom_exp, 1e-4);
    let day_f = clamp(G.exposure.w, 0.0, 1.0);
    let ext_in = ambient_cube_irradiance(ng) / PI;

    var interior_rad: vec3f;
    if (is_lit) {
        let art_scale = mix(1.18, 0.28, day_f) * inv_nom_exp * room_bright * max(inst_emissive, 0.0);
        interior_rad = (room.albedo * room.shade * light_col + room.fixture_emit) * art_scale
                     + room.albedo * ext_in * 0.05;
    } else {
        // Unlit dark room: deep cool slate-indigo interior with visible 3D wall/furniture silhouette depth.
        let dark_ambient = vec3f(0.022, 0.032, 0.054) * inv_nom_exp;
        let dark_shape = room.albedo * (0.42 + 0.58 * room.shade) * (0.62 + 0.38 * (1.0 - room.depth01));
        interior_rad = dark_shape * (dark_ambient * 1.65 + ext_in * 0.075);
    }

    // Partially lowered horizontal Venetian blinds on ~35% of panes (varied heights 0.15..0.55 from top).
    let has_blinds = h_b.x < 0.35;
    if (has_blinds) {
        let blind_drop = mix(0.15, 0.55, fract(h_b.x * 13.713));
        let blind_bottom = 1.0 - blind_drop;
        let in_blinds = smoothstep(blind_bottom - aa_px, blind_bottom + aa_px, pane_y);
        if (in_blinds > 0.001) {
            let slat_freq = 24.0;
            let slat_phase = fract((1.0 - pane_y) * slat_freq);
            let slat_sharp = 1.0 - smoothstep(0.14, 0.55, aa_px * slat_freq);
            let slat_gap = smoothstep(0.12, 0.22, slat_phase) * (1.0 - smoothstep(0.32, 0.42, slat_phase));
            let slat_trans = mix(0.32, mix(0.14, 0.78, slat_gap), slat_sharp);
            let bottom_bar = 1.0 - smoothstep(0.012, 0.024 + aa_px, pane_y - blind_bottom);
            let final_trans = mix(slat_trans, 0.08, bottom_bar);
            let slat_albedo = vec3f(0.12, 0.14, 0.18) * (ext_in * 0.12 + vec3f(0.018, 0.024, 0.036) * inv_nom_exp);
            let blinded = interior_rad * final_trans + slat_albedo * (1.0 - final_trans);
            interior_rad = mix(interior_rad, blinded, in_blinds);
        }
    }

    // Subtle recessed AO shadow where the glass meets the aluminum mullion frame.
    let edge_d = min(min(pane_x, 1.0 - pane_x), min(pane_y, 1.0 - pane_y));
    let recess_ao = mix(0.50, 1.0, smoothstep(0.0, 0.048, edge_d));
    interior_rad *= recess_ao;

    // Per-pane subtle curtain-wall glass warp + pillowing so adjacent panes catch distinct sky/neon glints.
    let pane_tilt = (vec2f(h_b.z, fract(h_b.z * 17.313)) - vec2f(0.5)) * 0.032;
    let pane_pillow = (vec2f(pane_x, pane_y) - vec2f(0.5)) * 0.024;
    var glass_warp = pane_tilt + pane_pillow;
    let rain = clamp(G.weather.x, 0.0, 1.0);
    if (rain > 0.02) {
        let rain_uv = vec2f(pane_x * 14.0 + h_b.z * 19.0, pane_y * 2.2 + G.time.x * 0.9);
        let rn = std_value_noise2_d(rain_uv);
        glass_warp += rn.yz * (0.008 * rain);
    }
    let n_glass = normalize(ng + T * glass_warp.x + B_up * glass_warp.y);

    if (dbg == DEBUG_ALBEDO) { return vec4f(clamp(room.albedo * room.shade, vec3f(0.0), vec3f(1.0)), 1.0); }
    if (dbg == DEBUG_NORMALS) { return vec4f(n_glass * 0.5 + 0.5, 1.0); }
    if (dbg == DEBUG_ROUGHNESS) { return vec4f(vec3f(0.06), 1.0); }
    if (dbg == DEBUG_METALLIC) { return vec4f(vec3f(0.0), 1.0); }
    if ((inst_flags & FLAG_UNLIT) != 0u) {
        return vec4f(max(interior_rad, vec3f(0.0)) * G.exposure.x, 1.0);
    }

    // Physical Schlick Fresnel (F0 = 0.05) + sky/horizon/urban reflection + GGX specular glints.
    let n_dot_v = clamp(dot(n_glass, v), 0.001, 1.0);
    let fresnel = IG_GLASS_F0 + (1.0 - IG_GLASS_F0) * pow(1.0 - n_dot_v, 5.0);
    let r_vec = reflect(-v, n_glass);

    // Sample real physical sky-view LUT + ambient horizon/ground radiance.
    let sky_lut = sky_radiance(r_vec);
    let sky_amb = ambient_radiance(r_vec, 0.05);
    let above_hor = smoothstep(-0.04, 0.08, r_vec.y);
    var env_refl = mix(sky_amb, max(sky_lut, sky_amb * 0.90), above_hor);

    // Subtle urban skyline / neon horizon bounce reflected in night/dusk architectural glass.
    let night_w = 1.0 - 0.78 * day_f;
    let hor_band = exp(-pow((r_vec.y - 0.02) * 5.2, 2.0));
    let az_var = 0.5 + 0.5 * sin(r_vec.x * 5.5 + r_vec.z * 4.1);
    let urban_bounce = mix(vec3f(0.14, 0.30, 0.52), vec3f(0.46, 0.28, 0.20), az_var * 0.45);
    env_refl += urban_bounce * (hor_band * 0.42 * night_w * inv_nom_exp);

    // Sharp glossy GGX specular surface (albedo = 0 so brdf_cos / local lights contribute pure glass specular).
    var s_glass = make_surface(vec3f(0.0), 0.06, 0.0, ao_ss, ng, n_dot_v);
    s_glass.f0 = vec3f(IG_GLASS_F0);
    let direct_spec = brdf_cos(n_glass, v, sun_l, s_glass) * G.sun_illum.xyz * sun_vis;
    let local_spec = eval_local_lights(world_pos, n_glass, v, s_glass);

    if (dbg >= DEBUG_SUN_SHADOW) {
        if (dbg == DEBUG_SUN_SHADOW) { return vec4f(vec3f(sun_vis) * mix(vec3f(1.0), shadow_layer_tint(world_pos, ng), 0.35), 1.0); }
        if (dbg == DEBUG_LIGHT_COUNT) {
            let c = f32(cluster_light_count(world_pos));
            return vec4f(clamp(c / 12.0, 0.0, 1.0), clamp(1.0 - abs(c - 4.0) / 6.0, 0.0, 1.0), clamp(1.0 - c / 4.0, 0.0, 1.0), 1.0);
        }
        if (dbg == DEBUG_DIRECT_ONLY) { return vec4f(max(direct_spec, vec3f(0.0)) * G.exposure.x, 1.0); }
        if (dbg == DEBUG_AMBIENT_ONLY) { return vec4f(max(env_refl * fresnel, vec3f(0.0)) * G.exposure.x, 1.0); }
        if (dbg == DEBUG_LOCAL_ONLY) { return vec4f(max(local_spec, vec3f(0.0)) * G.exposure.x, 1.0); }
    }

    var flash_spec = vec3f(0.0);
    let flash = clamp(G.weather2.y, 0.0, 1.0);
    if (flash > 0.001) {
        let flash_dir = normalize(vec3f(-0.30, 0.82, 0.35));
        let flash_illum = vec3f(0.62, 0.76, 1.0) * (0.68 / max(G.exposure.x, 1e-4));
        flash_spec = brdf_cos(n_glass, v, flash_dir, s_glass) * flash_illum * flash + env_refl * (fresnel * 0.85 * flash);
    }

    // Dark-tinted low-E glass transmission + Fresnel reflection + glossy specular glints.
    let glass_tint = vec3f(0.80, 0.88, 0.96) * m.base_color.rgb * inst_tint;
    let lo = interior_rad * (1.0 - fresnel) * glass_tint
           + env_refl * fresnel
           + direct_spec
           + local_spec
           + flash_spec
           + m.emissive.rgb * inst_emissive;

    return vec4f(max(lo, vec3f(0.0)) * G.exposure.x, 1.0);
}
