# Guide notes: audio (kiln_audio)

Written by the audio engineer. Honest scoring: a guide that mostly confirmed what I already knew is a 1 or 2.
These four guides are dense reverse-engineering notes of one specific upstream code path each; none of them is
a "how to build an audio engine" text, so most of what makes kiln_audio work came from general DSP knowledge.

## audio-mixer--jarikomppa-soloud (/data/blueprintbin/library/guides/sound-music/audio-mixer/audio-mixer--jarikomppa-soloud.md)
- Used for: the voice pool + per-block ranking + virtual voices in `crates/kiln_audio/src/mixer.rs` (`process_block`, rank at ~L360-385, `select_nth_unstable_by` at L374),
  `Voice::advance_virtual` (voice.rs L303), per-block gain ramps current -> target in `Voice::render` (voice.rs L328+), start-delay handling, bus-then-master summation, and a fixed-size scratch block.
- Adopted: "cap the number of mixed voices, advance the rest without summing them" (their tick-only voices; ours are the `virtual` voices that keep `phase` in sync, test `virtual_voice_resumes_in_phase`);
  partial partition of the candidate list by descending volume when over budget (we use `select_nth_unstable_by`, ties broken by voice id as the guide's "proposed" rule says);
  gain ramps computed as (target - current)/N per sample, including for the delay-silenced frames; a voice whose delay >= block length produces no read that block;
  Catmull-Rom (cubic Hermite) as the quality resampler; internal fixed block size independent of the device callback size (our output is bit-identical for any render chunking, test `offline_chunking_is_deterministic`);
  stable per-voice ids with the control side owning the handle.
- Not used / wrong / missing: the dirty-list rebuild, "tick flag" reservation prefix, planar stride rounded to 16 frames, 2^-20 fixed-point phase (I use f64), two-block history pool (I read the whole shared buffer directly,
  so no history is needed), buses-as-voices (nested bus instances as sources of a parent). Our buses are a flat sum, which is all the game needs. The guide's hard clip x0.95 is replaced by a look-ahead limiter + soft clipper.
  The SSE tail-gain quirk and the worked 4-frame fixture were interesting but not applicable to the staged scalar loops I ended up with. Nothing on a lock-free command channel, real-time safety, or the audio device; I needed all of that.
  Nothing on how to rank by *audibility* (gain x distance x priority) beyond "volume": that was mine.
- Helpfulness: 3. Good orientation on virtual-voice semantics and ramp arithmetic, and it validated the design before I wrote it; but I would have arrived at the same architecture.
- Counterfactual: I know SoLoud/FMOD-style voice virtualisation. Without the guide I would have built the same pool/rank/virtual-advance scheme; I might have forgotten the "delay frames still ramp" detail and the tie-break rule.

## procedural-audio-synthesis--starknightt-jungle-trail (/data/blueprintbin/library/guides/sound-music/procedural-audio-synthesis/procedural-audio-synthesis--starknightt-jungle-trail.md)
- Used for: the *structure* of the sound bank (`synth/bank.rs` `generate_all` L152, `SoundBank`): bake every clip at startup, seeded variants via additive seed offsets per (kind, variant) (`synth/sounds.rs::render`), work spread over scoped worker threads with a stable
  result order so output is independent of thread count, peak/loudness normalise at the end, a tail-to-head loop crossfade for non-periodic loops (`design::xfade_loop`, design/mod.rs L233), and a cap/skip policy when voices run out.
- Adopted: seed + offset-per-variant scheme; one stable key per clip; equal-power crossfade of the loop tail into the head for noise beds; "rate changes alter pitch and duration" for one-shot variation (PlayParams.pitch); the air-absorption low-pass cutoff
  shape clamp(c/(1+dist/k)) (my constants are different: 20 kHz/(1+d/45), floor 700 Hz); equal-power inverse-distance panning idea.
- Not used / wrong / missing: everything species-specific (bird note tables, cicada/cricket beds, exponential-wait bout scheduling, trail-progress weights); none of it maps to weapons, impacts, footsteps, explosions, servos. The guide has no
  percussive/impact synthesis, no filters-with-envelopes recipe for transients, no modal/FM/Karplus-Strong, no loudness model. It states the crossfade length and normalisation target are *not* established by the supplied files, so the two details I would
  have wanted most are explicitly missing. (My loop crossfades are 0.4-2.5 s, not 50 ms, because the beds are noise and a short fade makes an audible pump.)
- Helpfulness: 2. Reasonable confirmation of "bake at startup, seeded variants, off-thread" but the technique that does the work in this game (layered transient + body + tail design) is nowhere in it.
- Counterfactual: identical bank architecture; the sound designs themselves (design/*.rs, ~1500 lines) are entirely from my own DSP knowledge. I would have used a longer-than-50 ms loop crossfade either way.

## spatial-audio--valvesoftware-steam-audio (/data/blueprintbin/library/guides/sound-music/spatial-audio/spatial-audio--valvesoftware-steam-audio.md)
- Used for: only the reverb tail design in `reverb.rs`: FDN with a Hadamard feedback matrix (L45-110 `Fdn::tick`), per-line feedback gain from RT60 (`gain = 10^(-3 len/(sr RT60))`, the same quantity as their exp(-6.91 delay/(F RT60))), damping inside the loop,
  all-pass diffusers on the input (L167-168) and decorrelated sign patterns for the stereo output taps. The idea of "short early part + cheap parametric tail" informed splitting the environment into an open and a room network.
- Adopted: Hadamard-mixed delay network with orthonormal scaling (1/sqrt(N)), RT60 -> per-line gain, all-pass diffusion before the network. I used 8 lines, not their 16, and my own delay lengths and all-pass lengths (theirs are 225/341/441/556 at g = 0.5).
- Not used / wrong / missing: impulse-response transition/overlap compensation (convolution is out of scope), SH/ambisonic channels, band-split RT60 with energy-histogram fitting, any HRTF. Critically, the guide contains nothing about *direct-path* spatialisation, which is most of what the brief asked for:
  distance attenuation, ITD, head shadow, front/back cue, Doppler, occlusion mapping, air absorption. All of that came from general knowledge (Woodworth ITD, one-pole head shadow, inverse-distance clamp). I also found that the guide's per-line damping (fixed shelf per band) over-darkens
  short-line networks; I had to scale damping with line length myself (reverb.rs `Fdn::set`).
- Helpfulness: 2 (3 for the reverb part alone, 0 for direct-path spatial audio). Useful confirmation and a couple of constants, but it describes a convolution pipeline we explicitly do not build.
- Counterfactual: I would have written a Schroeder/FDN reverb from memory (I know the Hadamard FDN); likely a few dB different in density/ring. The open/room split and the slapback were my own.

## adaptive-music--tesselode-kira (/data/blueprintbin/library/guides/sound-music/adaptive-music/adaptive-music--tesselode-kira.md)
- Used for: the tempo clock in `music.rs` (`tick_frame` L397, `on_tick`, `on_bar_start`) and the quantisation rules: musical ticks counted on the audio thread, cues (stingers) held until the clock reaches the boundary (next beat), layer changes evaluated only on
  bar ticks, pause/resume keeping phase (clock keeps running while the score is disabled), tempo change applied at a bar boundary.
- Adopted: "advance the clock in musical ticks on the audio thread; release cues when the clock reaches their target" and the Now/Later/Never idea (reduced to: Later until the boundary tick, then Now); test cases modelled on the guide's validation plan (clock accuracy,
  quantised release, pause keeps phase).
- Not used / wrong / missing: the clock registry, ids, handle snapshots, chunked processing; the fractional-carry accumulation. I replaced the carry (`x = fraction + rate*N/F`) by computing tick n's frame as `base + round(n * tick_len)` in f64 so there is zero accumulated drift
  (my 5-minute test asserts exact equality with the ideal grid at every bar). The guide is about *scheduling sounds on a clock*; it says nothing about adaptive music proper: intensity smoothing, hysteresis, layer arrangement, stinger design, or procedural composition. All of that was mine.
- Helpfulness: 2. A tidy statement of the scheduling contract, but it is a small part of what the music system needs, and I would have written the quantisation logic the same way.
- Counterfactual: I would have written a sample-counting step sequencer with bar-quantised layer gates. Probably the same code; I might have used a floating-point accumulator and had to fix the drift in a test.

## Needed but not covered by any guide
- Sound design for the actual game: layered weapons/explosion/impact/footstep/enemy recipes, modal resonators, FM, Karplus-Strong, noise grains, seamless periodic loops (integer-cycle tones + steady-state period extraction).
- Loudness model and per-kind normalisation, look-ahead limiter + soft clipper, denormal handling (MXCSR FTZ/DAZ).
- Lock-free SPSC ring, the cpal 0.18 device layer (read from the crate source), null-device fallback, real-time-safety test with a counting allocator.
- Direct-path spatialisation (ITD, head shadow, front/back, Doppler, occlusion, propagation delay).
- Adaptive music: layer gating with hysteresis, one-layer-per-bar build, seeded phrase planning, synth voices for pad/bass/drums/arp/lead/stingers.
