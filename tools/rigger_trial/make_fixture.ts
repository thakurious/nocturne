/**
 * Builds the repository's own synthetic static humanoid fixture GLB with its test-fixtures function.
 *   tsx --tsconfig <driver tsconfig> make_fixture.ts <output.glb> [variant] [--tris N] [--height H]
 */

import { writeFile, mkdir } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

const REPO = process.env.VOXAGAME_DIR ?? "/data/kestrel-scratch/w4-W9/VoxaGame";
const fixtures = await import(
  pathToFileURL(path.join(REPO, "packages/core/src/humanoid-rig/test-fixtures.ts")).href
);

const argv = process.argv.slice(2);
const positional: string[] = [];
const flags: Record<string, string> = {};
for (let i = 0; i < argv.length; i++) {
  if (argv[i]!.startsWith("--")) flags[argv[i]!.slice(2)] = argv[++i]!;
  else positional.push(argv[i]!);
}
const out = positional[0];
if (!out) {
  console.error("usage: make_fixture.ts <output.glb> [variant] [--tris N] [--height H] [--offset x,y,z]");
  process.exit(2);
}
const variant = positional[1] ?? "a-pose";
const opts: Record<string, unknown> = { variant };
if (flags.tris) opts.targetTriangles = Number(flags.tris);
if (flags.height) opts.heightMeters = Number(flags.height);
if (flags.offset) {
  const [x, y, z] = flags.offset.split(",").map(Number);
  opts.rootOffset = [x, y, z];
}
const buf = await fixtures.buildStaticHumanoidGlb(opts);
await mkdir(path.dirname(out), { recursive: true });
await writeFile(out, buf);
console.log(JSON.stringify({ output: out, variant, bytes: buf.byteLength }));
