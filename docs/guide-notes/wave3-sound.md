# Guide notes: wave 3 sound (kestrel_sound)

Written after building the sound direction on top of the wave-1 bank. Scoring is the same as the
wave-1 notes: a guide that only confirmed something already decided is a 1 or 2. The four Blueprint
Bin guides are the same ones the audio engine was built from, and this pass is mostly *direction*
(which event plays which voice, when, how loud, how far) rather than synthesis, so they had less to
say here than they did for the mixer.

## Blueprint Bin guides

## audio-mixer--jarikomppa-soloud (/data/blueprintbin/library/guides/sound-music/audio-mixer/audio-mixer--jarikomppa-soloud.md)
- Used for: the priority bands in `crates/kestrel_sound/src/map.rs` (`Prio`, lines 17-29) and the per-kind loop cap in `loops.rs` (`MAX_PER_KIND`, `cap_nearest`). The guide's rule is that a fixed number of voices are mixed and the rest keep advancing unheard, ranked by volume.
- Adopted: rank by how audible a voice will be and let the loudest win, rather than the oldest. Own-weapon fire, explosions and player damage sit at 230-250 so a crowd of footsteps cannot push them out of the 48 real voices. Machine hums are capped at the nearest four per kind before they ever reach the mixer, which is the same idea applied one level up.
- Not used / wrong / missing: nothing in the guide is about *what* should outrank what. The bands themselves (a footstep at 90, a ricochet at 150, a grenade at 245) are a judgement call. The guide also says nothing about propagation delay, which turned out to be the sharpest bug in this pass.
- Helpfulness: 2. It confirmed the shape of the decision and no more.
- Counterfactual: the same bands, written from the engine's existing `audibility()` ranking. The cap of four per kind would have been there either way, because twelve wasps times a hum loop is a quarter of the voice budget before anyone shoots.

## procedural-audio-synthesis--starknightt-jungle-trail (/data/blueprintbin/library/guides/sound-music/procedural-audio-synthesis/procedural-audio-synthesis--starknightt-jungle-trail.md)
- Used for: the no-repeat variant picker in `director.rs` (`Picker::pick`) and the decision to keep drawing variants from a seeded `Rng` rather than the clock.
- Adopted: the guide's "draw variant, then gain, then rate, and never the same one straight away" order. `Picker` keeps the last variant per category and redraws when it would repeat, and the gain and pitch jitter are drawn after it, from the same stream, so the whole choice is a function of the seed and the event history.
- Not used / wrong / missing: the guide is about birds and insects. Its bout scheduler, habitat weights and call counts do not map onto gunfire. It also does not say how much pitch jitter is too much; the +-2.5% on the body and none on the mechanism click came from the research brief, not from here.
- Helpfulness: 2. Useful as a reminder that the variation has to be in the choice of buffer and not only in playback rate, which the wave-1 notes already said.
- Counterfactual: identical picker. The one thing I might have skipped without it is storing the last variant per *category* rather than globally, and a global last-variant breaks as soon as a footstep and a shot alternate.

## spatial-audio--valvesoftware-steam-audio (/data/blueprintbin/library/guides/sound-music/spatial-audio/spatial-audio--valvesoftware-steam-audio.md)
- Used for: the enclosure crossfade in `mix.rs` (`environment`, `estimate_enclosure`) and `SoundDirector::set_enclosure`. The guide's point that the early part and the tail are different things, and that the tail should be swapped rather than one reverb serving every space, is what the engine's open-versus-room split already implements.
- Adopted: drive one parameter, `enclosed` in 0..1, and let it move both the decay and the brightness together instead of authoring per-room presets the snapshot cannot support. The shell can pass a real value; without one, nearby props stand in for "between containers". A nearby blast pushes the same parameter for a fraction of a second, which is the muffled moment after a close explosion.
- Not used / wrong / missing: the whole of the guide is about convolution, overlap compensation and spherical harmonics. None of that is available here, and none of it helps decide *when* the listener is enclosed. The prop-count estimate is a guess and I expect it to be wrong indoors; that is why the setter exists.
- Helpfulness: 1. It named the split I was already going to use. It did not supply a single constant I kept.
- Counterfactual: the same setter and the same 0..1 blend. I would not have written the overlap-compensation arithmetic, and I did not.

## adaptive-music--tesselode-kira (/data/blueprintbin/library/guides/sound-music/adaptive-music/adaptive-music--tesselode-kira.md)
- Used for: holding the combat state between events in `mix.rs` (`CombatState`, `step_combat`) instead of recomputing an intensity every frame and handing the music a noisy target.
- Adopted: the guide's idea that a cue is either now, later, or never, and that "later" means waiting for a boundary rather than acting immediately. Applied one level up: an alert raises the state at once, but it only falls back to calm after 12 seconds of nothing, and to alert after 6. The music engine already changes layers on bar lines, so the director's job is to stop handing it a target that flips.
- Not used / wrong / missing: the guide is about a clock and cue release, not about deciding that the player is in a fight. There is no hysteresis figure in it. The 6 s and 12 s windows are mine, chosen so a reload in the middle of a fight does not drop the percussion and a finished fight does not score the next minute.
- Helpfulness: 2. It settled the question of *where* the smoothing should live (in the state, not in the target), which I might have got wrong.
- Counterfactual: I would have smoothed the intensity number with a time constant and let the engine's own hysteresis do the rest. That chatters when shots arrive in bursts, because the target keeps being nudged; the state machine does not.

## External references

## docs/references/audio.md (sections 3 and 5)
- Used for: the weapon layering in `map.rs::weapon_layers` (mechanism, body, tail as three voices, tail sent mostly to the reverb), the distance treatment of explosions (`ExplosionFar` in `kiln_audio`, `director.rs::explosion`), the footstep gain from speed and crouch (`map.rs::foot_gain`), and the bus ducking in `mix.rs`.
- Adopted: own weapon non-spatial with the tail coming from the room rather than baked into the shot; a far explosion is a different sound with the crack removed, not the near sound turned down; footsteps quieter and slightly lower in pitch when crouched; music and ambience pulled down under fire and released over about half a second. The +-2.5% pitch on the body and a stable mechanism click is the brief's variation budget (section 3.12), scaled down because four variants already exist.
- Not used / wrong / missing: the per-layer recipes in section 3 (N-wave crack, PhISEM sand, blade-pass drone) describe synthesis, and the bank already exists. I added only the far explosion, because no amount of playback trickery makes a 4 kHz crack sound like a distant rumble. The ISO air-absorption table was not applied per voice; the engine's distance low-pass already does a version of it, and replacing it mid-wave risked every other test.
- Helpfulness: 4. This is the document that actually says what the game should sound like. The guides do not.
- Counterfactual: without it I would have played one voice per event at a fixed gain. The layering, the far-explosion split and the crouch duck are the parts I would not have thought to separate.

## What no guide covered
- Propagation delay that is not a whole mixer block. The engine held a delayed voice out for whole blocks and then started it at the beginning of the block, so a blast at 150 m arrived about 80 ms early. Fixed in `kiln_audio` by keeping the fractional part of the delay for the voice to consume (`voice.rs::advance_virtual`). No guide mentions delay at all.
- Which of two surfaces a collision should sound like. Metal against sand should ring, not thud. `louder_surface` is a hand-written ranking.
- How to know the listener is indoors from a snapshot that has no rooms in it. The prop-count estimate is explicitly a fallback.
- A bullet whiz derived from a tracer segment. The closest-approach test is geometry, and nothing in the library discusses it.
- Bullet impacts from a single shotgun blast arriving together and flooding the mixer. The pellet cull (drop the quiet half at random) is a fix for a problem the guides do not have, because they never schedule ten sounds in one tick.
