# nocturne CLI (`nocturne_cli`)

Agent-first command-line interface for the Nocturne engine. Binary name is `nocturne`
(`cargo run --release -p nocturne_cli -- <command>`). Every command prints one compact deterministic JSON
envelope to stdout (`{ "ok", "command", "value", "files", "error" }`) and exits 0 on success or 1 on failure.

## Commands

- `nocturne commands` — prints the complete command tree, flags, expected value schemas and world command
  rules for progressive discovery by agents.
- `nocturne probe-image <path.png> [--pixels x1,y1;x2,y2]` — decodes a PNG via the `png` crate and reports
  width/height, min/mean/max/p50/p95 linear luminance and sRGB luma, mean RGB (sRGB and linear), dark
  (`< 0.02` linear luma) and bright (`> 0.95`) pixel fractions, plus exact RGB8/sRGB/linear/luma values at
  each requested zero-based top-left pixel.
- `nocturne world-run <script.json> [--continue-on-error]` or `nocturne world-run --inline '[...]'` — executes
  a JSON array of `nocturne_world` command objects sequentially on a fresh deterministic `World`, stopping at
  the first error by default, and returns final `WorldStats` plus per-step values and events.
- `nocturne accept [--skip-gpu]` — runs `python3 tools/check_docs.py`, `python3 tools/check_arch.py` and
  `cargo test --release -p nocturne_world -p nocturne -p nocturne_cli` from the workspace root; a command that
  cannot be spawned is a hard failure (`check_could_not_run`).

## Modules

- `src/envelope.rs`: `Envelope`, `ErrorInfo` and deterministic single-line JSON formatting.
- `src/probe.rs`: PNG decode, pixel spec parsing, luminance/RGB statistics and exact pixel probes.
- `src/main.rs`: CLI dispatch, `commands` discovery JSON, `world-run` transcript builder and `accept` runner.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Envelope` | `pub struct Envelope` | Shared command envelope with `success`, `failure`, `failure_with_value` and `to_json`. |
| `ErrorInfo` | `pub struct ErrorInfo` | Structured CLI error `{ code, message, expected, hint }`. |
| `COMMANDS_JSON` | `pub const COMMANDS_JSON: &str` | Static progressive command tree JSON printed by `nocturne commands`. |
| `commands_json` | `pub fn commands_json() -> &'static str` | Borrow the command discovery JSON. |
| `run_cli` | `pub fn run_cli(args: &[String]) -> Envelope` | Dispatch CLI arguments (without argv[0]) into one envelope. |
| `run_script` | `pub fn run_script(source: &str, continue_on_error: bool) -> (bool, String, Option<ErrorInfo>)` | Execute a world command script on a fresh world and build the transcript value JSON. |
| `ImageData` | `pub struct ImageData` | Decoded RGBA8 image (`width`, `height`, `pixels`). |
| `LumaStats` | `pub struct LumaStats` | Min/max/mean/p50/p95 luma statistics. |
| `decode_png` | `pub fn decode_png(path: &Path) -> Result<ImageData, ErrorInfo>` | Decode a PNG file to RGBA8 with structured errors. |
| `parse_pixel_spec` | `pub fn parse_pixel_spec(spec: &str) -> Result<Vec<(u32, u32)>, ErrorInfo>` | Parse `--pixels x1,y1;x2,y2`. |
| `probe_image` | `pub fn probe_image(path: &Path, pixels: &[(u32, u32)]) -> Result<String, ErrorInfo>` | Build the `probe-image` value JSON for a file and requested pixel list. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_cli` — 18 unit tests covering envelope formatting,
  `commands` discovery JSON validity, synthetic PNG probes with exact RGB/luma values and OOB/missing/invalid
  errors, pixel spec parsing, multi-step deterministic `world-run` execution, stop-on-error and
  continue-on-error transcripts, inline/file argument handling and CLI error envelopes.
- `nice -n 10 cargo run --release -p nocturne_cli -- commands`
- `nice -n 10 cargo run --release -p nocturne_cli -- probe-image <png> --pixels 640,400;100,100`
- `nice -n 10 cargo run --release -p nocturne_cli -- accept --skip-gpu`

## Feature limits

- `probe-image` reads PNG only (8/16-bit grey, RGB, RGBA, indexed via EXPAND) and treats alpha as opaque for
  luma statistics; it does not composite transparency over a background.
- `world-run` supports only the built-in `nocturne_world` commands; there is no script variable interpolation
  or assertion DSL beyond querying/list/stats steps.
- `accept` skips GPU tests in `--skip-gpu` mode; GPU suites must be run separately under the GPU lock.
- JSON output is hand-serialised (no serde); `accept` embeds only tail excerpts of check stdout/stderr.
