/**
 * Driver for the VoxaGame local humanoid auto-rigger (unmodified clone under
 * /data/kestrel-scratch/w4-W9/VoxaGame). Usage:
 *   tsx --tsconfig <driver tsconfig> rig.ts <input.glb> <output.glb> [--yaw DEG] [--pins file.json]
 * Prints one JSON line on stdout. Imports the rigger straight from the clone; nothing is copied here.
 */

import { readFile, writeFile, mkdir } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

const REPO = process.env.VOXAGAME_DIR ?? "/data/kestrel-scratch/w4-W9/VoxaGame";
const riggerDir = path.join(REPO, "packages/core/src/humanoid-rig");
const engine = await import(pathToFileURL(path.join(riggerDir, "engine.ts")).href);
const types = await import(pathToFileURL(path.join(riggerDir, "types.ts")).href);

function parseArgs(argv: string[]) {
  const positional: string[] = [];
  const flags: Record<string, string> = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]!;
    if (a.startsWith("--")) {
      const key = a.slice(2);
      const value = argv[++i];
      if (value === undefined) throw new Error(`missing value for --${key}`);
      flags[key] = value;
    } else {
      positional.push(a);
    }
  }
  return { positional, flags };
}

function readJsonChunk(glb: Uint8Array): any {
  const dv = new DataView(glb.buffer, glb.byteOffset, glb.byteLength);
  const jsonLen = dv.getUint32(12, true);
  const jsonText = new TextDecoder().decode(glb.subarray(20, 20 + jsonLen));
  return JSON.parse(jsonText);
}

function quatRotate(q: number[], v: number[]): number[] {
  const [x, y, z, w] = q as [number, number, number, number];
  const [vx, vy, vz] = v as [number, number, number];
  const ix = w * vx + y * vz - z * vy;
  const iy = w * vy + z * vx - x * vz;
  const iz = w * vz + x * vy - y * vx;
  const iw = -x * vx - y * vy - z * vz;
  return [
    ix * w + iw * -x + iy * -z - iz * -y,
    iy * w + iw * -y + iz * -x - ix * -z,
    iz * w + iw * -z + ix * -y - iy * -x,
  ];
}

function worldPositions(json: any): Record<string, number[]> {
  const nodes: any[] = json.nodes ?? [];
  const byName: Record<string, number> = {};
  nodes.forEach((n, i) => { if (n.name) byName[n.name] = i; });
  const world = new Map<number, { p: number[]; q: number[] }>();
  const walk = (idx: number, parentP: number[], parentQ: number[]): void => {
    const n = nodes[idx] ?? {};
    const t = n.translation ?? [0, 0, 0];
    const r = n.rotation ?? [0, 0, 0, 1];
    const rp = quatRotate(parentQ, t);
    const p = [parentP[0] + rp[0], parentP[1] + rp[1], parentP[2] + rp[2]];
    // parent * local quaternion
    const [px, py, pz, pw] = parentQ as [number, number, number, number];
    const [lx, ly, lz, lw] = r as [number, number, number, number];
    const q = [
      pw * lx + px * lw + py * lz - pz * ly,
      pw * ly - px * lz + py * lw + pz * lx,
      pw * lz + px * ly - py * lx + pz * lw,
      pw * lw - px * lx - py * ly - pz * lz,
    ];
    world.set(idx, { p, q });
    for (const c of n.children ?? []) walk(c, p, q);
  };
  const sceneIdx = json.scene ?? 0;
  const roots = json.scenes?.[sceneIdx]?.nodes ?? [];
  for (const r of roots) walk(r, [0, 0, 0], [0, 0, 0, 1]);
  const out: Record<string, number[]> = {};
  for (const name of types.CANONICAL_22_JOINTS as readonly string[]) {
    const idx = byName[name];
    if (idx !== undefined && world.has(idx)) out[name] = world.get(idx)!.p.map((x) => Number(x.toFixed(4)));
  }
  return out;
}

const { positional, flags } = parseArgs(process.argv.slice(2));
if (positional.length < 2) {
  console.error("usage: rig.ts <input.glb> <output.glb> [--yaw DEG] [--pins file.json]");
  process.exit(2);
}
const [inputPath, outputPath] = positional as [string, string];
const inputBytes = await readFile(inputPath);
const options: Record<string, unknown> = {};
if (flags.yaw !== undefined) options.facingYawDeg = Number(flags.yaw);
if (flags.pins !== undefined) {
  const pins = JSON.parse(await readFile(flags.pins, "utf8"));
  options.landmarkOverrides = pins;
}
if (flags.height !== undefined) options.targetHeightMeters = Number(flags.height);

const t0 = performance.now();
const result = await engine.runLocalHumanoidAutoRig(new Uint8Array(inputBytes), options);
const seconds = (performance.now() - t0) / 1000;
const peakRssMb = process.resourceUsage().maxRSS / 1024;

let outputBytes = 0;
let joints: Record<string, number[]> = {};
let counts: Record<string, unknown> = {};
if (result.bytes) {
  await mkdir(path.dirname(outputPath), { recursive: true });
  await writeFile(outputPath, result.bytes);
  outputBytes = result.bytes.byteLength;
  const json = readJsonChunk(result.bytes);
  joints = worldPositions(json);
  const prims = (json.meshes ?? []).flatMap((m: any) => m.primitives ?? []);
  let vertices = 0;
  let triangles = 0;
  for (const p of prims) {
    const posAcc = json.accessors?.[p.attributes?.POSITION];
    vertices += posAcc?.count ?? 0;
    const idxAcc = p.indices !== undefined ? json.accessors?.[p.indices] : undefined;
    triangles += Math.floor((idxAcc ? idxAcc.count : posAcc?.count ?? 0) / 3);
  }
  counts = {
    nodes: (json.nodes ?? []).length,
    skins: (json.skins ?? []).length,
    skinJoints: json.skins?.[0]?.joints?.length ?? 0,
    animations: (json.animations ?? []).length,
    clips: (json.animations ?? []).map((a: any) => a.name),
    meshes: (json.meshes ?? []).length,
    primitives: prims.length,
    vertices,
    triangles,
    extensionsUsed: json.extensionsUsed ?? [],
  };
}

const line = {
  input: inputPath,
  output: result.bytes ? outputPath : null,
  mode: result.route === "local-autorig" ? "local-autorig" : result.status,
  status: result.status,
  route: result.route,
  reasonCodes: result.reasonCodes,
  diagnosticZh: result.diagnosticZh ?? null,
  warnings: result.warnings,
  seconds: Number(seconds.toFixed(3)),
  timingsMs: result.timingsMs,
  peakRssMb: Number(peakRssMb.toFixed(1)),
  inputBytes: inputBytes.byteLength,
  outputBytes,
  landmarkRevision: result.landmarkRevision,
  derivedGlbSha256: result.derivedGlbSha256 ?? null,
  landmarks: result.landmarks ?? null,
  joints,
  counts,
  metrics: result.metrics ?? null,
};
console.log(JSON.stringify(line));
