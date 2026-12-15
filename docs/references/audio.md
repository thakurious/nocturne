# Procedural game audio: external references

Research brief for the audio and music engineers of Kestrel Range. Tags like [S3] point at the source index in section 1.
"(our judgement)" marks advice that is ours, not taken from a source. Numbers without a tag are either arithmetic we
did ourselves (shown) or are flagged. Nothing here was auditioned: nobody has listened to the current bank, and this
document cannot replace listening.

Conventions: sr = 48 kHz. Times in ms unless stated. "Layer" = one signal path summed into the sound.

## 1. Source index

Depth: 1 = glance, 5 = complete working reference. "READ partly" means the parts we relied on were read in full text;
see the note on each. The fetch tool summarised web pages, so for pages marked (summarised) the numbers come from that
summary of the page text, which we did not re-verify character by character. PDFs marked (pdftotext) were read as extracted text.

| id | title | author / org | year | URL | type | depth | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | Designing Sound, "Practicals" Pd example patches: 30 Guns, 31 Explosions, 17 Thunder, 18 Wind, 26 Footsteps, 25 Helicopter, 21 Motors, 23 Fans, 16 Electricity, 9 Creaking Door, 32 Rocket Launcher | Andy Farnell (MIT Press companion code) | 2010 | https://mitp-content-server.mit.edu/books/content/sectbyfn/books_pres_0/8375/designing_sound.zip/practical30.html (same path, practical31, 17, 18, 26, 25, 21, 23, 16, 09, 32 .html; index at .../index.html) | official code examples of a book | 4 | READ partly (patch code as summarised by the fetch tool; the book's prose chapters NOT READ, book is not freely online) | Concrete filter frequencies, Q, envelope times and signal flow for gun, explosion, thunder, wind, footsteps, rotor, motor, fan, electricity, creak, rocket launcher |
| S2 | Audio EQ Cookbook | Robert Bristow-Johnson (W3C Note host) | 1990s | https://www.w3.org/TR/audio-eq-cookbook/ | reference | 5 | READ fully | Exact biquad coefficients for LP/HP/BP/notch/APF/peak/shelves |
| S3 | Physical Audio Signal Processing: FDN, FDN Stability, Karplus-Strong pages | Julius O. Smith III, CCRMA | 2010 | https://ccrma.stanford.edu/~jos/pasp/Feedback_Delay_Networks_FDN.html ; .../FDN_Stability.html ; .../Karplus_Strong_Algorithm.html | online book | 4 | READ partly (FDN structure, stability, KS structure; absorption-filter and delay-length sections NOT fetched) | FDN as Gamma*Q feedback, stability = spectral norm < 1, KS structure |
| S4 | The Art of VA Filter Design v2.1.0 | Vadim Zavalishin, Native Instruments | 2018 | https://www.native-instruments.com/fileadmin/ni_media/downloads/pdf/VAFilterDesign_2.1.0.pdf | free book PDF (pdftotext) | 5 | READ partly (ch.3 TPT/zero-delay feedback, ch.4.4 SVF digital model, 1-pole TPT) | TPT state-variable filter equations, prewarped g |
| S5 | Effect Design Part 1: Reverberator and Other Filters, JAES 45(9) | Jon Dattorro | 1997 | https://ccrma.stanford.edu/~dattorro/EffectDesignPart1.pdf | paper (pdftotext) | 4 | READ partly (Table 1 default parameters, topology discussion, output tap table; the delay-length numbers inside Fig. 1 were not recoverable from the extracted text except 672+EXCURSION and 908+EXCURSION) | Plate reverb structure, default decay/damping/diffusion values, modulated tank taps |
| S6 | A Structural Model for Binaural Sound Synthesis, IEEE T-SAP 6(5) | C. P. Brown, R. O. Duda | 1998 | https://escholarship.org/content/qt0cr9d23p/qt0cr9d23p_noSplash_c6f0ae8be6c4003ba4f479c6ef3d369b.pdf | paper (pdftotext) | 4 | READ partly (prose and structure read; the equations and Table I did not survive text extraction, see section 4.9 for what is and is not verified) | Head-shadow filter structure, pinna events (6 events, 32 taps, ~0.7 ms), shoulder echo, what matters perceptually |
| S7 | FoleyAutomatic: Physically-based Sound Effects for Interactive Simulation and Animation, SIGGRAPH 2001 | K. van den Doel, P. G. Kry, D. K. Pai | 2001 | https://www.cs.mcgill.ca/~kry/pubs/foleyautomatic/foleyautomatic.pdf | paper (pdftotext) | 5 | READ partly (sections 2 modal model, 4 impact/scrape/roll force models read; code/results skimmed) | Modal model equation, impact force shape, micro-collisions, fractal scraping noise, rolling = lowpassed scrape |
| S8 | Modeling Bill's Gait: Analysis and Parametric Synthesis of Walking Sounds, AES 22nd Intl Conf | Perry R. Cook | 2002 | https://soundlab.cs.princeton.edu/publications/billsgait.pdf | paper (pdftotext) | 4 | READ fully | PhISEM particle model for gravel/snow/leaves, heel/toe envelope with 8 breakpoints, measured gravel resonances |
| S9 | Acoustical modeling of gunshots including directional information and reflections, AES Conv. Paper 8494 | Robert C. Maher | 2011 | https://nios.montana.edu/rmaher/publications/maher_aes_1011_8494.pdf | paper (pdftotext) | 4 | READ partly (sections 1-3 and Table 1 skimmed in full text) | Arrival order and timing of crack, blast and ground reflections (.308 at 8.4 m), directivity, image-source method for gunshots |
| S10 | Summary of Gun Shot Acoustics | Robert C. Maher | 2006 | https://fdn.montana.edu/rmaher/publications/maher_aac_0406.pdf | note (pdftotext) | 3 | READ fully | Muzzle blast 3-5 ms, N-wave interval under 200 us, Mach cone angle, ground reflection of shock |
| S11 | Synthesis of bandlimited classical waveforms using integrated polynomial interpolation, JASA 131(1) | V. Valimaki, J. Pekonen, J. Nam | 2012 | https://mac.kaist.ac.kr/pubs/ValimakiPeknenNam-jasa2012.pdf | paper (pdftotext) | 4 | READ partly (PolyBLEP tables I to III) | PolyBLEP residual polynomials for 2-point and 4-point correction |
| S12 | Sound absorption in air, ISO 9613-1 equation (a secondary page that reproduces the standard's formulas and code) | Gorbatschow SonarDocs | n/a | https://gorbatschow.github.io/SonarDocs/sound_absorption_air_iso.en | web page (summarised) | 4 | READ (the ISO 9613-1:1993 standard itself is paywalled: NOT READ; we cross-checked magnitudes against well-known ~5 dB/km at 1 kHz, 20 C, 50 %RH) | Full absorption formula, relaxation frequencies, constants |
| S13 | EBU R 128 (2023) Loudness normalisation and permitted maximum level | EBU | 2023 | https://tech.ebu.ch/docs/r/r128.pdf | standard-like recommendation (pdftotext) | 3 | READ partly (target level, true peak, tolerances) | -23 LUFS, -1 dBTP, BS.1770 gating context |
| S14 | pyloudnorm meter.py (parameters of the ITU-R BS.1770 K-weighting and gating, read as an independent implementation) | C. Steinmetz | 2019 | https://raw.githubusercontent.com/csteinmetz1/pyloudnorm/master/pyloudnorm/meter.py | open-source implementation (summarised; we take only parameters, no code) | 2 | READ (ITU-R BS.1770 itself: NOT READ, the ITU URL returned 404) | K-weighting shelf and high-pass parameters, 400 ms/75 % blocks, -70 LKFS and -10 LU gates, -0.691 offset |
| S15 | On Lossless Feedback Delay Networks, IEEE TSP 65(6) | S. J. Schlecht, E. A. P. Habets | 2017 | https://ar5iv.labs.arxiv.org/html/1606.07729 | paper (summarised) | 3 | READ partly | Unitary matrices are lossless for any delays; equal delays sound unnatural |
| S16 | Audio for Multiplayer & Beyond: Mixing Case Studies from Battlefield: Bad Company and Frostbite (Develop 2008) | David Mollerstedt, DICE | 2008 | https://www.slideshare.net/slideshow/audio-for-multiplayer-beyond-mixing-case-studies-from-battlefield-bad-company-frostbite/3128141 | slides (summarised, no notes) | 3 | READ partly (the slide text only: HDR concept, 135/95 dB figures, master-unit chain; no curve parameters) | HDR audio concept, loudness-based priority, master chain |
| S17 | Finding your way with High Dynamic Range audio in Wwise | Designing Sound | 2013 | https://designingsound.org/2013/06/21/finding-your-way-with-high-dynamic-range-audio-in-wwise/ | long-form article (summarised) | 3 | READ | Sliding loudness window, dB SPL authoring, pumping warnings |
| S18 | The Euclidean Algorithm Generates Traditional Musical Rhythms (BRIDGES 2005) | Godfried Toussaint | 2005 | https://cgm.cs.mcgill.ca/~godfried/publications/banff.pdf | paper (pdftotext) | 4 | READ partly (sections up to the rhythm catalogue) | Bjorklund/Euclidean E(k,n) construction, named patterns |
| S19 | Producing Audio for Halo (GDC 2002 transcript, "They're Random, Baby") | Martin O'Donnell, Bungie | 2002 | https://halo.bungie.org/misc/gdc.2002.music | talk transcript (summarised) | 3 | READ | in/loop/out soundtags, weighted loop variants, silence between cues, transition types |
| S20 | Interview: Hello Games' audio director on the sound and music of No Man's Sky | Paul Weir / Laced Records | 2016 | https://www.lacedrecords.com/blogs/blog/interview-hello-games-audio-director-on-the-sound-and-music-of-no-man-s-sky | interview (summarised) | 2 | READ (Audiokinetic Q&A returned 403 and the GDC Vault talk is gated: NOT READ) | Generative music = rules on top of a random file player; foreground/background shifting |
| S21 | Synthesizing Drums: The Bass Drum (Synth Secrets) | Gordon Reid, Sound On Sound | 2002 | https://www.soundonsound.com/techniques/synthesizing-drums-bass-drum | magazine article (summarised) | 3 | READ | Kick model: harmonic low source, pitch moves about a couple of semitones only, click from noise burst or fast-swept filter |
| S22 | Practical Snare Drum Synthesis (Synth Secrets) | Gordon Reid, Sound On Sound | 2002 | https://www.soundonsound.com/techniques/practical-snare-drum-synthesis | magazine article (summarised) | 3 | READ | 909 snare: 180 Hz and 330 Hz shell tones, split noise paths; little pitch decay |
| S23 | Low-Frequency Intensity Modulation of High-Frequency Rotor Noise (arXiv 2310.01056) | W. J. Baars, D. Ragni, TU Delft | 2023 | https://arxiv.org/pdf/2310.01056 | paper (pdftotext) | 2 | READ partly (abstract and introduction only) | Drone "buzz" is intensity modulation of HF noise at blade-pass rate, strongest slightly below the rotor plane |
| S24 | Chuck Russom: special gun sound design (layer model mech / body / punch / sweeteners, tail) | Designing Sound | 2010 | https://designingsound.org/2010/04/chuck-russom-special-gun-sound-design/ | practitioner article (summarised) | 2 | READ | Layer anatomy and the "tail matters" claim; no numbers |
| S25 | First-person shooter gun sound design | Lior Ortega | n/d | https://www.liortega.com/post/first-person-shooter-gun-sound-design | practitioner article (summarised) | 2 | READ | Five-layer model transient/body/sub/mech/tail, mech placed slightly before transient, indoor/outdoor/distance tail swaps, clip before limiter, ~80 Hz for small speakers |
| S26 | Free-free bar and marimba bar partial ratios (BYU physics paper, Rochester PHY103 notes, Stanford CCRMA percussion notes, Csound modal frequency manual) | various | various | https://physics.byu.edu/docs/publication/3137 ; https://ccrma.stanford.edu/CCRMA/Courses/150/percussion.html ; https://csound.com/manual/misc/modalfreq/ | web search result snippets only | 2 | READ partly (search snippets; pages not opened) | Uniform free-free bar ratios 1 : 2.76 : 5.40 : 8.93; marimba tuned 1 : 4 : ~10 |
| S27 | Weapon sound design for sci-fi shooters | Game Developer (Gamasutra) | n/d | https://gamedeveloper.com/audio/weapon-sound-design-for-sci-fi-shooters | article (summarised) | 1 | READ (thin: workflow only, no recipes) | Plan per-event sounds (fire, empty, reload, overheat), near/far sets |
| S28 | CRYENGINE docs: Weapons and Sound | Crytek | n/d | https://cryengine.com/docs/static/engines/cryengine-3/categories/1114113/pages/13205649 | vendor docs | 2 | READ partly (search snippet only) | Tail as a separate event tied to environment reverb, fired after a burst ends |
| S29 | Overwatch: The Elusive Goal, Play by Sound (GDC 2016) and press coverage | S. Lawlor, T. Neumann, Blizzard | 2016 | https://gdcvault.com/play/1023010/Overwatch-The-Elusive-Goal-Play | talk (gated) | 2 | NOT READ (GDC Vault video only; only press snippets seen: "importance" value per source drives the mix) | none relied on |
| S30 | Valhalla DSP blog (Getting Started With Reverb Design, Reverbs: Diffusion, allpass delays...) | Sean Costello | 2021 | https://valhalladsp.com/2021/09/20/getting-started-with-reverb-design-part-1-dev-environments/ | blog | 3 | NOT READ (403 on fetch; only search snippets: delays average under ~0.1 s, modulated lengths, filters in each feedback path) | not relied on beyond those snippets, tagged as such |
| S31 | DOOM (2016) soundtrack process coverage (Bethesda, Inverse, Vice, GDC 2017 talk) | Mick Gordon | 2016-17 | https://bethesda.net/en-US/news/behind-the-music-of-doom-2016-with-mick-gordon-part-1 | interviews | 2 | NOT READ (snippets only: sine/sub plus noise through heavy hardware distortion; "change the process, change the outcome") | not relied on |
| S32 | Tymoczko, A Geometry of Music (OUP 2011) and Science 2006 article | Dmitri Tymoczko | 2011 | https://en.wikipedia.org/wiki/Dmitri_Tymoczko (pointer page) | book | 2 | NOT READ (book not free; only secondary snippets: efficient voice leading = small total movement) | the voice-leading rule in section 6 is our judgement informed by this idea |

Sources we looked for and could not use: Brandt "Hard sync without aliasing" (minBLEP), Valimaki and Huovilainen 2007 PolyBLEP article (IEEE SPM; no free PDF found,
we used the 2012 follow-up S11), musicdsp.org archive, van den Doel "The sounds of physical shapes", Cook "Real Sound Synthesis for Interactive Applications"
(book), Steam Audio and Resonance Audio documentation, Duda and Martens range dependence, Clerwall's GDC 2009 HDR deck (the EA page returned 404),
ITU-R BS.1770 spec text, Wwise interactive-music documentation, Left 4 Dead director papers, Schlecht and Habets echo-density paper, JOS sections on FDN absorption filters
and delay lengths. These are repeated in section 8.

## 2. Critique of the current bank

What exists (from the code and R/captures/audio/report.txt), compared with what the sources say. Everything here is read from code,
measurements and the RifleShot/WindLoop spectrograms, never from listening.

### 2.1 Pulse rifle (`weapons.rs::rifle`, 0.60 s, centroid 769 Hz, loudness -16 LUFS, crest 18 dB)
Code: 4 ms HP click; 120 ms noise crack through a band-pass swept 7 kHz to 1.8 kHz (decay about 11 ms); a saw "zip" swept 3.4 kHz to 420 Hz in 140 ms;
FM sweep; thump 185 to 66 Hz; metal modal ring at 1250 Hz; 600 ms low-passed noise tail. The spectrogram shows a strong, smooth falling ridge in the first
~150 ms and a 0-150 Hz block (the thump) that dominates the first 200 ms, then fast dark decay with periodic horizontal ripples.
- The falling saw/FM sweep is the textbook "laser pew". Real gun sounds do not contain a high smooth falling tone. The physical sources are a 3-5 ms blast and, if supersonic, an N-wave under 200 us [S10]. A designer's "power" comes from transient plus body plus tail [S24][S25]. Recommendation: keep the energy character but move it out of the mid/high band: see section 3.1.
- Crack decays in ~11 ms and the "click" in <1 ms: fine for a blast (3-5 ms, [S10]), but the crack is a swept band-pass, so it reads as a "tss" noise tick. A real crack is a step-like pressure impulse whose spectrum is broad and tilted. Use an impulse pair (N-wave, section 3.1) shaped by a sharp HP, not a noise burst through a falling BP.
- Tail is 0.6 s total and low-passed at 1.1 kHz, inside the sound. Sources say the tail is where character and "power" live and that tails are separate, environment-linked events [S24][S28]. In an open mesa the tail is reflections (cliffs, ground), not a noisy lowpass. Move it to the reverb send plus discrete echoes (section 5.2).
- Centroid 769 Hz for a rifle crack is low if the crack is meant to be present; expected measured centroid for a gunshot with real crack is much higher, 1.5 to 3 kHz in the first 20 ms (our judgement). Measure centroid per time slice (section 7).
- Spectrogram ripples: a regular horizontal ripple pattern in the tail is a comb or FM sideband signature; probably the metal ring/KS interplay. Check that it is not an audible "metallic whine" (needs a listen).
- Variant spread: 10 percent jitter on a few frequencies (c.j(f, 0.1)) changes pitch, not structure. Section 3.12 gives a variation budget.

### 2.2 Scattergun (centroid 133 Hz, rms -11 dB, loud -15 LUFS)
A centroid of 133 Hz means the sound is mostly boom and the crack is buried. A 12-gauge blast has significant energy up to several kHz; the 133 Hz centroid
suggests a dull, mushy result (our judgement; needs listening). Code uses noise crack (6 kHz to 900 Hz sweep, 30 ms) plus 400 ms low-pass sweep body plus 130 to 36 Hz boom plus comb "barrel flutter" at 4.7 ms (about 213 Hz) with metal ring at 480 Hz. Changes: raise the high band, add pellet N-wave spread (several impulse pairs within 1 to 6 ms, section 3.2), cut the sustained 750 Hz tail into environment reflections.

### 2.3 Launcher thump (centroid 495 Hz)
Structure (95 to 30 Hz thump, 650 Hz puff, KS tube 112 Hz, pop, fizz) is close to what Farnell's rocket launcher does (chamber resonance with harmonics 1..5, a 100 Hz back-pressure burst with 100 ms attack and 320 ms decay, a 1.7 kHz exit blast decaying over 860 ms, mechanical handling at 300/826/3100 Hz) [S1-rocket]. Gap: no staged sequence (chamber close, back pressure, exit at 90/120/140 ms in Farnell's patch) and no "handling" metal clunk. Add the sequence and a separate 120 to 600 ms propellant hiss for the grenade flight.

### 2.4 Explosion (4.2 s, centroid 186 Hz)
Code: pre-click, 78 to 23 Hz sub drop, 9.5 kHz to 450 Hz swept noise burst, 1.3 kHz pink body, crackle debris (110 events, 700 to 6000 Hz), long tail. This is broadly the right anatomy [S1-explosions][S1-thunder]. Gaps:
- Distance variants do not exist as separate assets; at distance the crack and HF must vanish first, the rumble arrives later and longer (section 3.4, [S1-thunder] for the delay/LP distance idea and the ISO numbers in 4.8).
- No delayed secondary: real large blasts produce a ground-borne/low rumble tail plus echo off terrain; Farnell's thunder uses 25 random echo taps up to 12 s through a 1 kHz band-pass [S1-thunder].
- The low "sub drop" 78 to 23 Hz sine is below the response of laptop speakers (our judgement). Mix a harmonic layer (2x, 3x of the sub, or a saturated copy) so the weight survives small speakers; Ortega adds an ~80 Hz enhancer layer for exactly this reason [S25].

### 2.5 Impacts and prop collisions (modal, per material)
Code uses `modal_hit` with ratio tables (METAL_RATIOS, PLATE_RATIOS) and thumps. FoleyAutomatic shows what is missing: impact excitation should be a short force pulse whose duration controls perceived hardness, followed by micro-collision pulse trains at the first ~4 modal frequencies for hard impacts (within 15 ms), with energy scaling and per-contact-location mode gains [S7]. Rolling and scraping are not modelled: `Slide` is the only continuous contact sound. Rubber centroid 77 Hz and PropCollide_Rubber centroid 44 Hz (rms -13 dB, the loudest) look like thumps with almost no contact transient: a rubber/crate impact still has a 1 to 3 ms contact click and is rarely the loudest prop sound (our judgement).

### 2.6 Footsteps (0.32 s each, per surface)
A one-shot per footstep is fine for scheduling but lacks heel/toe structure: Cook's analysis shows a step envelope has ~8 breakpoints and heel/toe events are perceptually important for identity [S8]; Farnell's patch has heel (first third of the stance), ball and toe windows [S1-footsteps]. Sand: Footstep_Sand peaks at 0.27, centroid 313 Hz. Dry sand and gravel are granular (particle model [S8]) with a high resonance (gravel measured LPC resonance 6.5 kHz r=0.93 for 1.5 cm stones and 12.7 kHz r=0.84 for 0.3 cm stones [S8]); a 313 Hz centroid reads as thud/"dirt", not sand. Needs a grain layer (section 3.8).

### 2.7 Wind (`ambience.rs::wind`, 24 s loop, centroid 609 Hz, loud -32 LUFS)
Code: pink noise through two moving band-passes (320 and 850 Hz centres, Q 1.1 and 1.6), a 130 Hz low-pass, a Q 28 whistle at 1450 +/- 450 Hz, smoothstep gusts. The spectrogram shows broadband fill to the top of the plot at all times (consistent with Q about 1 band-passes of pink noise leaving a wide skirt, and the unfiltered pink path sums in). For a high, dry desert the sources suggest: wind is band-limited noise with distinct resonant components (Farnell's wind: five resonant bands at 200/Q40, 400/Q40, 800/Q1, and two 1000 Hz/Q60 "howl/wire" voices whose centre moves 1000 to 2000 Hz with wind speed; leaves = 200 to 4000 Hz band) driven by a shared wind-speed control made of a 0.1 Hz swell plus gust and squall noise (low-passed at 0.5 and 3 Hz) [S1-wind]. Actions: hard low-pass the bed (about 2.5 to 4 kHz, 24 dB/oct); add a separate, very quiet and gust-gated sand-hiss band (3 to 6 kHz); let the whistle be a narrow high-Q resonance gated by gust speed; add edge/pole "howl" voices as in Farnell (section 3.10).

### 2.8 Machines, drones, enemies
- DroneHumLoop (centroid 469 Hz) and WalkerServo: see sections 3.9 and 3.10. A multirotor's character is blade-pass harmonics plus HF noise that is amplitude-modulated at the blade-pass rate [S23], not a single hum.
- Enemy alerts (WalkerAlert centroid 2.4 kHz, DroneAlert 1.3 kHz): author doubts are right to be raised; recommendation in 3.11 (mechanical scan/lock-on cues with servo + relay + data-chirp, avoiding vocal-like or musical-interval beeps).

### 2.9 Reverb, spatialisation, limiter (what exists vs what the references say)
- Two 8-line FDNs with Hadamard feedback are consistent with theory [S3][S15] (any orthogonal Q with gains |g|<1 is stable; unitary matrices are lossless for any delay set). Missing versus references: frequency-dependent RT60 per line with proper shelf filters (JOS/Dattorro: HF damping in loop [S5]), slow delay modulation (Dattorro modulates two tank taps with excursion of 16 samples at 29761 Hz [S5]), early reflections / image sources for outdoor slapback [S9], and per-zone presets.
- Global reverb only: needs per-zone set and crossfade (section 5.3).
- ITD + head shadow + pan exist; no elevation cue. Brown-Duda show elevation is carried mainly by pinna "events" whose delay varies with elevation (about 100 to 300 us for the prominent trough/ridge pair) and that their timing matters more than amplitude [S6]. See section 5.5 for a cheap elevation filter.
- Limiter: 96-sample look-ahead (2 ms) exists. True-peak check is not in the existing measurements (peaks are sample peaks): check inter-sample peaks via 4x oversampling (section 4.10, [S13] -1 dBTP).

### 2.10 Level and balance (measured)
Loudness numbers in the report are per-sound LUFS-like values normalised to design targets: RifleShot -16, ShotgunShot -15.2, Explosion -14.3, Footstep -27, Wind -32, scenario_40s -19.8 LUFS with peak 0.917. The design spacing (weapons 11 to 16 dB above footsteps, ambience 16 dB below weapons) is a reasonable starting point (our judgement; compare section 5.8). The scenario's -19.8 LUFS integrated is 3.2 dB above the broadcast target of -23 [S13], which is acceptable for a game (our judgement), but check the dynamic range (loudness range, section 7).

### 2.11 Music
Functional rather than composed, by the author's own account. Recommendations are in section 6: chord vocabulary with voice-leading, Euclidean patterns [S18], intensity with hysteresis, long silences between cues as Halo does [S19], and patch designs that carry weight (detuned saws, sub, filtered noise, drum models [S21][S22]).

## 3. Sound recipes

Reading guide. Each recipe lists layers with start time t (ms from trigger), duration, source, filter, pitch movement, relative level
(dB re the loudest layer) and randomisation. Values tagged [S#] come from the cited source; the rest is our judgement built on that
structure and must be tuned by ear. Where a number is a design target rather than a measurement, it is written as "target".

### 3.0 Physical facts every weapon recipe rests on
- Muzzle blast lasts about 3 to 5 ms and is strongest on the barrel axis; it falls off with off-axis angle [S10]. A .357 Magnum measured 10 to 15 dB SPL lower behind the gun than on-axis [S9]. Consequence: the player's own weapon is heard from behind the muzzle, so a "realistic" own-weapon sound has less blast and nearly no supersonic crack; game weapons exaggerate this on purpose (our judgement). Enemy fire aimed at the player is on-axis: louder, and with a crack.
- A supersonic bullet adds a shock wave (N-wave): fast rise to overpressure, ramp to underpressure, abrupt return. Interval between the two shocks is proportional to projectile size and under 200 us for a bullet a few cm long [S10]. At 48 kHz that is 7 to 10 samples between the positive and negative edges. Spectrally that places the crack's energy around and above ~2.5 kHz (our arithmetic: half-period 0.2 ms ~ 2.5 kHz).
- The Mach cone half-angle is asin(1/M), M = V/c. Example: 3000 ft/s (~914 m/s) at room temperature, M = 2.67, angle ~22 degrees [S10].
- A listener near the bullet path hears the crack BEFORE the muzzle blast. Measured example, .308 (831.5 m/s bullet, c = 328 m/s at -7 C), mic 8.4 m from the rifle, 1.6 m above ground, bullet passing about 0.5 m from the mic [S9]: shock wave at ~5.5 ms, a small reflection from the mic stand at 7 ms, the ground reflection of the shock at 14 ms, the muzzle blast at 21 ms, the ground reflection of the blast at ~23 ms. Use these as a timing template for an enemy shot heard from ~8 m (scale the 21 ms blast delay by d/343 for other distances).
- Blast reflections off the ground and nearby surfaces are a large part of the received energy; Maher models gunshots as a directional source plus image sources (direct + reflections), each reflection delayed by path difference and scaled by distance and reflection coefficient [S9]. This is exactly how to build an outdoor tail cheaply (section 5.2).
- Practitioner layer model: transient (the click), body (the main full-range character), punch/sub (low boom), mechanical details (action, placed slightly BEFORE the main transient), and tail (reverb/decay). The first few hundred ms of a shot carry little character; neglecting the tail makes guns weaker and more alike; keep layer counts small ("less is always more"); transient clipping before the limiter protects the transient; add ~80 Hz content so it survives laptop speakers [S24][S25]. Tails are separate events linked to the environment, and in sustained fire the tail plays after the burst [S28].

### 3.1 Pulse rifle (energy weapon that must feel powerful, not a "pew")
Principle (our judgement): the "pew" is a monotonic falling mid/high tone. Weight comes from (1) a hard, wide-band transient, (2) a body with real
low-mid noise energy plus a short pitched thump, (3) a sub that is delayed a few ms so it does not blur the click, (4) a short, non-tonal "discharge" layer
for the energy identity, and (5) an environmental tail made by the reverb/echo system, not baked into the clip.
Farnell's gun patch is a useful skeleton: 4 triggers: shell tick at 0 ms; 20 ms "barrel" chirp and 100 ms noise burst fired 12 ms later; an N-wave generator at +44 ms; the dry sum then runs through an 8-band parallel band-pass bank with random centres (100 to 3100 Hz in the code) and a tanh waveshaper, plus a tail path (400 ms delay buffer, comb sweep over 500 ms, reverb) [S1-guns]. Its numbers: noise burst BP 3 kHz Q2 + HP 40 Hz, 7 ms delay, 100 ms linear decay; N-wave delayed copy 40 ms low-passed at 100 Hz then summed; mechanical clicks: noise HP 300 Hz through band-passes 256 Hz to 11 kHz, Q 3 to 46, decays 8 to 70 ms [S1-guns].

| layer | t (ms) | length | source and filter | pitch / filter motion | level | randomise |
|---|---|---|---|---|---|---|
| mech click | -3 to -1 | 6 to 25 | noise through 2 to 3 band-passes 1 to 6 kHz, Q 10 to 40, or 2 modal resonators at 2.2 and 4.1 kHz T60 8 to 15 ms (Farnell receiver click) [S1-guns] | none | -16 | timing +-0.7 ms, centre +-10 % |
| N-wave crack | 0 | 1 to 3 | +1 impulse, then -1 impulse 7 to 10 samples later (0.15 to 0.2 ms, [S10]), through HP 1.2 kHz (2 pole), soft-clip at the end | none | 0 (reference) | gap 6 to 10 samples |
| blast noise | 0 | 40 to 90 | white noise, exponential decay tau 12 to 25 ms; filter chain: HP 150 Hz, then SVF band-pass Q 0.8 whose centre moves 1800 to 450 Hz (exp) over 60 ms | band-pass centre falls about 2 octaves | -3 | decay +-20 %, start centre +-10 % |
| thump | 2 | 90 to 140 | sine, pitch exp from 170 to 60 Hz over 35 ms, amplitude exp decay tau 28 ms; add 2nd harmonic by tanh drive 2 to 3 | 1.5 octaves down | -2 | start 150 to 190 Hz |
| sub | 4 to 6 | 70 to 120 | sine 48 to 58 Hz, 3 ms attack, tau 30 ms; this is the layer that people feel; keep below -4 dB of the thump so laptops do not distort | none | -4 | f +-4 Hz |
| energy discharge | 3 | 60 to 110 | white noise fed to a feedback comb whose delay is 1/f with f = 650 to 1100 Hz, feedback 0.55 to 0.7, low-passed at 6 kHz in the loop; amplitude envelope fast attack (1 ms), tau 22 ms. The comb frequency may glide down at most ~10 % over its life | small glide only | -10 | f +-12 % |
| resonant ring | 3 | 120 to 250 | 3 modal resonators (receiver/emitter coil) ratios from a free-free bar 1 : 2.76 : 5.40 [S26], f1 700 to 1400 Hz, T60 40 to 120 ms | none | -14 | f1 +-8 %, T60 +-25 % |
| vent hiss (optional, 40 to 140 ms later) | 60 to 140 | 60 to 120 | noise HP 4 kHz to LP 9 kHz, bell envelope | slight rise | -20 | gate by heat state |
| tail | n/a | n/a | do not bake; send 30 to 50 % of the summed layers (HP 200 Hz) to the zone reverb and the echo taps of section 5.2 | | | |

Shape the sum: soft-clip (tanh or similar) the transient and body layers together at drive 1.5 to 2.5, then the shared limiter. Clipping first protects the click from being squashed by the limiter [S25].
Pitch of rapid-fire repeats: successive shots in a burst get +-2 % pitch on the thump/sub only and a different comb frequency; at 80 ms between shots (Farnell's auto-fire metro [S1-guns]) layers overlap, so limit total voices.
Do NOT: use a saw or FM sweep with a smooth fall of more than half an octave above 1 kHz; it is the laser signature (our judgement).
A "pulse" identity without a pew: make the discharge layer a train of 3 to 5 short comb bursts 6 to 9 ms apart (a pulsed discharge). The burst repetition is heard as "pulse" at speed; the sub and thump keep weight.

### 3.2 Scattergun
- Blast is wider and longer: treat the main blast noise as 6 to 12 ms of full-bandwidth noise (target; typical firearm blasts are 3 to 5 ms [S10], a shotgun charge is larger), then 150 to 350 ms body.
- Layers: crack/blast noise as above but HP 600 Hz, decay tau 35 to 60 ms, centre sweep 4000 to 500 Hz over 150 ms; mid-body noise BP 250 to 1200 Hz, tau 90 ms (this is what fills the 133 Hz centroid hole); boom: sine 120 to 34 Hz over 120 ms, tau 80 ms, with tanh drive 2.5; sub 38 to 44 Hz, 5 ms delayed.
- Pellet scatter: 6 to 9 short impulse pairs spread over 0.5 to 4 ms with random gaps and amplitudes 0.3 to 1 (a smeared crack). Optional: apply the 4.7 ms comb "barrel flutter" the code already uses, but at 25 % depth.
- Remove mud: shallow notch -3 to -4 dB around 250 to 350 Hz Q 1 on the summed shot (our judgement).
- Action sound: separate pump clack ~420 to 520 ms after the shot: two modal clicks (1.5 and 3.2 kHz T60 12 ms) plus a 60 ms sliding noise (Farnell slide: HP 1 kHz, BP centre ramping from 4500 Hz up ~200 Hz over 200 ms, Q 4, level 0.03 [S1-guns]).

### 3.3 Grenade launcher (thump and launch)
Staged sequence after Farnell's rocket launcher: chamber-close, back-pressure, exit [S1-rocket]: fire event at +140 ms after the press in his patch (chamber closed at 90, back-pressure at 120); exit blast = noise BP 1700 Hz Q 1, 860 ms decay; back-pressure = noise BP 100 Hz Q 2, 100 ms attack and 320 ms decay; chamber resonance = harmonics x1..x5 of a fundamental ramping from 227 Hz, each through its own band-pass (so a hollow tube); handling = sines at 300, 826 and 3100 Hz with 30 to 300 ms decays; flight = noise through comb-resonator and band-pass bank at x1, x3, x5, x7 multiples, ramped up 90 ms and faded over 8 s; reload = noise BP ~6.5 kHz Q 45 with HP 1.5 kHz, ~60 ms bursts [S1-rocket].
For a grenade launcher "thoomp" (low, round): sub/thump 90 to 40 Hz over 120 ms; tube resonance 105 to 130 Hz KS or comb with T60 250 ms (the code has this); puff noise LP 650 Hz with 12 ms attack, tau 120 ms; exit pop BP 1.4 kHz 15 ms; propellant fizz noise HP 2.2 kHz, 400 to 700 ms, low level -22 dB (the code has this). Add: mechanical clunk (Farnell handling sines at 300 and 826 Hz, 40 and 120 ms) 6 ms BEFORE the thump; and a separate "flight whoosh" voice that follows the grenade (Doppler from the mixer) as a band-limited noise 400 to 2500 Hz with gain by speed.

### 3.4 Explosion (close, mid, far)
Farnell's explosion factory (practical 31) uses five paths: fireball = noise BP 70 Hz Q 1 then two LP 70 Hz and HP 5 Hz (a very low rumble) with envelope ramps to 100 ms and 8 s; shockwave = a 10 ms ramp through wrap and cosine (a chirp burst), HP 1 Hz; blast = noise through BP 6 kHz Q 1 and a VCF 7 kHz Q 2 with decaying cutoff and randomised sub-decays (8 to 29 values with 80 ms delays); pressure wave = a long (10 s buffer) delay loop with feedback 0.99, LP 10 kHz, HP 10 Hz, delay swept; plus a moving comb [S1-expl]. Thunder (practical 17): rumble = noise LP, sample-and-hold, HP 100 Hz, envelope 50 ms attack to 8 s decay; deep boom = noise LP 80 Hz HP 15 Hz, clip +-1 after gain 12, 2 s attack and 20 s decay; afterimage = noise BP 333 Hz Q 4; echo field = 25 delay units with random 0.5 to 1 s base times and BP 1 kHz Q 2; distance = variable delay time 50 to 6050 ms and three LP 100 Hz stages [S1-thunder].

Close explosion (< 30 m), target duration 3.5 to 5 s (the code's 4.2 s is fine):
| layer | t (ms) | length | recipe | level |
|---|---|---|---|---|
| shock click | 0 | 8 to 15 | N-wave-like pulse pair, then chirp (Farnell shockwave: cos of a 10 ms wrapped ramp), HP 800 Hz | -6 |
| blast | 0 | 250 to 1200 | white noise; SVF low-pass cutoff exp 9500 to 450 Hz over 1.2 s (existing), Q 0.7; amplitude tau 150 to 220 ms | 0 |
| fireball/body | 15 | 1500 to 2500 | pink noise LP 1300 Hz plus noise BP 70 to 120 Hz (Farnell fireball); attack 15 to 100 ms, tau 450 ms | -3 |
| sub drop | 0 to 20 | 1500 to 2500 | sine exp 78 to 23 Hz over 0.9 s PLUS a harmonic copy (tanh drive 3, HP 60 Hz) so small speakers get 100 to 180 Hz | -2 |
| debris | 120 to 3600 | event train | 80 to 140 crackle events, rate decays exponentially (initial 60/s to 4/s); each event = noise burst 2 to 12 ms through BP 700 to 6000 Hz Q 2 to 6, gain random 0.1 to 0.7; a few (6 to 12) larger thuds: LP 250 Hz, 40 ms; falling pieces at 900 to 2500 ms | -9 to -14 |
| ground rumble | 60 | 2500 to 5000 | noise LP 80 Hz HP 15 Hz after Farnell "deep", slow attack 200 to 600 ms, decay 3 to 4 s | -8 |
| tail | n/a | n/a | zone reverb send + echo taps; RT60 target for open desert 1.0 to 1.8 s with the low band longer than the high band | |
Randomise: sub start 70 to 90 Hz, blast tau +-20 %, debris count +-30 %, debris start offset +-80 ms, shock chirp length 8 to 14 ms.

Distance variants (do not just turn the volume down). Arithmetic from the ISO 9613-1 formulas [S12] (our computation with the formula, magnitudes cross-checked against the well-known ~5 dB/km at 1 kHz, 20 C, 50 % RH): attenuation in dB per km:
| conditions | 125 Hz | 500 Hz | 1 kHz | 2 kHz | 4 kHz | 8 kHz |
|---|---|---|---|---|---|---|
| 20 C, 50 % RH | 0.4 | 2.7 | 4.7 | 9.9 | 29.7 | 105 |
| 30 C, 15 % RH (dry desert afternoon) | 0.8 | 3.3 | 6.5 | 18.6 | 64.1 | 214 |
| 20 C, 25 % RH | 0.7 | 2.5 | 5.5 | 16.9 | 59.4 | 193 |
| 5 C, 40 % RH | 0.5 | 2.1 | 6.5 | 22.8 | 73.0 | 170 |
At 300 m in the dry-afternoon case: 4 kHz loses ~19 dB, 8 kHz ~64 dB (inaudible), 2 kHz ~5.6 dB, 500 Hz ~1 dB, before the 1/r spreading loss (-6 dB per doubling). So a far explosion keeps its low/mid body and loses the crack within a few hundred metres. Practical far-variant recipe (our judgement):
- mid (30 to 150 m): LP 6 to 8 kHz (2 pole), shock click -10 dB and softened (LP 3 kHz), debris reduced 40 %, add 1 or 2 echo taps (section 5.2), onset delay d/343 s (mixer does this).
- far (150 to 600 m): LP 1.5 to 3 kHz (4 pole), no click, blast rise time slowed to 20 to 120 ms (HF removal and scattering smear the onset), body decay +30 %, debris only as a low rumble band 150 to 900 Hz, ground rumble relatively +3 dB, echo field of 3 to 8 taps from 0.4 to 3 s. Render these as separate bank entries or as one clip with a distance-driven per-voice LP and send level (cheaper: use the voice LP plus a crossfade to a pre-baked far tail).
- the engine already applies per-voice Hermite resampling and a distance LP (20 kHz/(1+d/45), floor 700 Hz, from guide notes): replace the formula with a table built from the ISO numbers above (section 4.8 gives a closed form).

### 3.5 Bullet impacts and ricochets
General: a short hard transient (1 to 3 ms) + a material-specific resonant body + (for loose ground) a grain cloud. Scale by impact energy: loudness roughly +6 dB per doubling of speed (our judgement), brighter with speed (contact time shrinks, section 3.6).
| material | transient | body | grain/other | duration |
|---|---|---|---|---|
| sand/dirt | 1 ms click LP 3 kHz, -12 dB | thud: sine 120 to 70 Hz, tau 18 ms | grain cloud (PhISEM style [S8]): 40 to 120 grains over 100 to 220 ms, each an exponentially decaying noise burst tau ~1 to 3 ms, passed through one 2nd-order resonator at 2 to 5 kHz r = 0.8 to 0.9; particle energy state decays with alpha_s about 0.995 per sample (Cook's tests used 0.95 to 0.9999) [S8] | 200 to 350 ms |
| rock/concrete | 1 to 3 ms HP 2 kHz crack | 3 to 5 modes inharmonic, f1 600 to 2200 Hz, ratios random in 1 : 1.6 to 7 with +-5 % jitter, T60 20 to 90 ms | spall pieces: 3 to 10 small clicks 5 to 80 ms later at 3 to 7 kHz | 150 to 400 ms |
| metal | 0.5 to 2 ms click 3 to 8 kHz | free-free-bar ratios 1 : 2.76 : 5.40 : 8.93 [S26], f1 350 to 1800 Hz, T60 150 to 700 ms, with decay faster for higher modes (T60_n = T60_1 / (1 + 0.5 (f_n/f_1 - 1)), our judgement) | optional sizzle noise BP 6 kHz 40 ms | 300 to 900 ms |
| wood | 1 to 2 ms click LP 4 kHz | 3 to 5 modes f1 150 to 500 Hz T60 40 to 150 ms; use Farnell's wooden-floor band bank pattern (BP 95 to 201 Hz Q 20 to 90) for hollow planks [S1-footsteps] | splinter ticks | 120 to 350 ms |
| energy/machine | click + zap | FM burst carrier 1 to 3 kHz index 3 decaying in 30 ms | arc crackle: Farnell spark (random-gated chirps, HP 300 Hz) [S1-elec] | 150 to 550 ms |
Ricochet: a pitched whine. Source: noise through a very narrow band-pass (Q 15 to 40) at 2.5 to 5 kHz gliding DOWN 30 to 50 % over 250 to 500 ms (the tumbling bullet receding: a Doppler-like fall, our judgement), amplitude exp decay, 2 to 3 distinct "ping" sine components 30 to 80 ms apart. Start with the material impact click, then the whine 5 to 20 ms later.

### 3.6 Rigid-body collisions (props, crates, barrels, debris), driven by impact energy
Model (FoleyAutomatic [S7]): a modal object M = {f_n, d_n, a_nk}; impulse response y_k(t) = sum_n a_nk exp(-d_n t) sin(2 pi f_n t); modal gains a_nk depend on where the object is hit; the model's cost is O(N) per sample and modes can be added or removed for graceful degradation [S7]. Decay time: amplitude exp(-d t) gives T60 = 6.91/d (our derivation: ln 1000 = 6.91).
Excitation: contact force pulse. A good generic form is 1 - cos(2 pi t / tau) for 0 <= t <= tau, hardness is conveyed mainly by tau, and the exact shape matters little [S7]. Very hard contacts are ~50 us in reality but a one-sample impulse sounds too clean; S7 simulates the micro-collisions as a short burst of impulse trains at the first ~4 modal frequencies within about 15 ms, which "sounded very convincing" for a small hard object hitting a large resonating one [S7].
Mapping from the physics engine (our judgement): v = normal impact speed (m/s); amplitude gain g = clamp((v/8)^1.0 * mass_factor, 0, 1) mapped to dB (-40 to 0); tau = tau_ref * (v_ref / v)^0.2 (Hertz contact duration scaling; shorter, brighter hits at higher speed); excitation spectrum = low-pass with cutoff ~ 1/(2 tau) (a 1 ms pulse has most energy below ~500 Hz, a 0.2 ms pulse below ~2.5 kHz). Per-contact random mode gains (x0.5 to 1.5) emulate location. Voice-limit: coalesce several impacts within 30 ms into one event with summed energy.
Per-material starting tables (target values, our judgement; use bar/plate ratios from [S26] where it applies):
| object | f1 (Hz) | ratios | T60 (ms) | extra |
|---|---|---|---|---|
| steel panel/door | 250 to 900 | 1 : 2.76 : 5.40 : 8.93 (bar) or random 1 : 1.6 : 2.9 : 4.7 : 7.1 (plate-like) | 300 to 1500 | rattle: 3 to 6 sub-events 20 to 80 ms later |
| steel drum/barrel | 100 to 180 | bar ratios + a 700 to 1500 Hz ring | 500 to 1200 | boom body: LP noise 200 Hz 60 ms |
| wood crate | 120 to 400 | 1 : 2.1 : 3.4 : 5.8 | 60 to 200 | hollow thunk |
| concrete block | 400 to 1500 | random 1 : 1.5 to 6 | 30 to 120 | low thump 70 to 110 Hz 50 ms |
| rubber/foam | none | n/a | n/a | LP-noise thump only; add 1 ms contact click so it is not inaudible |
Contact roughness for scraping and rolling [S7]: scraping force = fractal noise (power spectrum ~ omega^beta) through a resonant filter ("reson") whose centre frequency scales with the contact (slip) velocity; resonance width sets how pitched or random the surface sounds; fractal dimension D = beta/2 + 2 and D correlates with perceived roughness; the audio-force volume goes as speed x normal force under Coulomb friction [S7]. Rolling = the same model plus an extra low-pass with adjustable cutoff (large radius sees only large-scale roughness); rolling also couples more strongly to the object's own modes (a gammatone gamma=2 model driven by noise works better than a pure modal model [S7]); our judgement: add a periodic amplitude modulation at rotation rate v/(2 pi R) for rolling (S7 notes periodicity may matter for hearing rolling vs sliding but gives no formula).
Implementation sketch: slip speed s drives (a) the scrape reson centre f = f0 (s/s_ref) clamped 300 to 6000 Hz, (b) gain proportional to sqrt(N s), (c) modal bank excited by the filtered noise (not by white noise) at -6 dB, so the scrape rings the object.

### 3.7 Energy hum (gauntlet), electricity, arcs
Farnell electricity: two phasor oscillators at 100.2 and 99.8 Hz (beat 0.4 Hz), summed and clipped to +-0.5, multiplied by an envelope made from noise low-passed at 2 Hz twice, squared, scaled by 500 and offset 20; then a comb (80 ms delay, feedback 0.2, LP 3 kHz damping); sparks are a high-passed (300 Hz) chirp impulse randomly gated with threshold detect and a formant filter; the sparks sync to the hum [S1-elec].
For the gravity gauntlet: keep a low saw/sine stack (110 and 55 Hz is fine) but replace the 6 Hz sine tremolo with noise-driven slow amplitude (LP 1 to 3 Hz noise, depth 20 %), add the 80 ms comb at fb 0.2 for "room in the device", and a 100 to 400 Hz buzz clipped hard at low level; add rare sparks (0.3 to 1.5 per second, Poisson), each a 5 to 25 ms HP 300 Hz chirp with decaying BP at 2 to 7 kHz. Loop must be integer cycles (existing steady-state extraction handles this).

### 3.8 Footsteps per surface
Structure [S8][S1-footsteps]: a step is ~8 envelope breakpoints with heel and toe events; Farnell splits each foot's 0 to 1 phase into heel (0 to 0.333), ball (0.125 to 0.875) and toe (0.667 to 1) windows; heel/ball weights swing with speed (ball weight = speed x 1.7 + 0.5) [S1-footsteps]. Target step timing (our judgement): contact 0; heel strike peak at 0 to 15 ms; ball/toe event at 60 to 140 ms (amplitude 0.4 to 0.7 of heel); toe-off scuff 200 to 260 ms (amplitude 0.1 to 0.25) for hard/loose surfaces.
Granular layer [S8]: particle sound = noisy excitation of a system resonance. Model: each sample, draw a random number; if < N (collision probability constant) add energy to an exponentially decaying state variable (decay alpha_s 0.95 to 0.9999 per sample); output = state x noise through one 2nd-order resonator (pole radius r 0.7 to 0.99, f 1 to 8 kHz) [S8]; analysis estimate of N is 1 to 1000+ (gravel N estimates: 23 for 1.5 cm stones and ~1070 for 0.3 cm stones; resonance 6460 +-701 Hz r = 0.932 for the big stones, 12670 +-3264 Hz r = 0.843 for the small ones) [S8]. Because N is a probability per sample, convert for 48 kHz: grains per second = N_per_sample x 48000 (our arithmetic; Cook used 22 to 44 kHz files and the units are per-sample estimates, so tune by ear).
| surface | heel layer | grain/texture layer | extras |
|---|---|---|---|
| dry sand/dust (dominant on the mesa) | LP 150 Hz noise thump, tau 25 ms, -6 dB | PhISEM: resonator 2.8 to 4.5 kHz r 0.85, N high (dense hiss), envelope = stance window 90 to 160 ms with 15 ms attack, LP at 8 kHz; plus 8 to 25 audible bigger grains | soft toe scuff 3 to 6 kHz 40 ms |
| gravel/rock scree | 2 ms click + thump | PhISEM: resonator 5 to 7 kHz r 0.93, N medium (20 to 80 audible grains per second per kg) | stone knock modal 1 to 2.5 kHz T60 20 ms (rare) |
| rock (solid) | 1 to 2 ms click LP 5 kHz + modal 600 to 2500 Hz, 3 modes, T60 25 to 60 ms | none | dull thump 90 to 130 Hz |
| concrete | click + modal f1 500 to 1200 Hz T60 20 to 50 ms + thump 80 Hz | slight grit 4 kHz 15 ms | slap echo handled by reverb |
| metal grating | modal f1 200 to 900 Hz bar ratios [S26], T60 100 to 400 ms, plus rattle (3 sub-hits 15 to 50 ms apart) | none | squeak: 2 to 3 kHz glide 40 ms (rare) |
| wood | hollow: Farnell wood bank BP 95/90, 123/20, 134/90, 139/90, 154/90, 156/90, 189/90, 201/70 [S1-footsteps] excited by the heel impulse | creak: stick-slip (3.9) at 5 % probability | |
Variation: shuffle bag of 6 recordings per surface per foot, heel/toe interval +-15 %, level +-2 dB, LP cutoff +-12 %, pitch +-2.5 %; alternate left/right with 1 to 2 dB and 5 % spectral tilt difference. Sand variants must differ in grain seeds AND in resonator frequency (+-8 %).

### 3.9 Servo, motor and actuator sounds (hexapod walker, turrets)
Source-filter and phasor models from Farnell: motor = phasor at (max speed x speed envelope) driving (a) a rotor/brush layer: noise BP 4 kHz Q 1 times a constant, (b) a stator layer: wrap(2 x phase) -> cos -> squared -> 1/(1+x^2) pulse, which has harmonics at twice the phasor rate, (c) optional resonant tube: osc 178 Hz added into a cos shaper and HP 180 Hz; speed envelope from a rise/fall with pow exponent 6 [S1-motor]. The fan model adds blade pass pulses and two feedback "conduit" delays 22 ms (fb 0.3) and 70 ms (fb 0.499) [S1-fan]. Gear ratios in his engine model: oscillators at 2.81x and 9.41x and 1.45x the engine speed, levels 0.33, 0.2, 0.14 [S1-heli].
Servo recipe (our judgement, structure from the above): control s(t) in 0..1 = joint speed. Fundamental f0 = 120 + 700 s Hz (slew 60 to 180 ms up, 100 to 250 ms down), generated as a band-limited pulse (PolyBLEP saw, 4.3) through a resonant low-pass at 3 x f0 (Q 3); gear mesh partials at 2.81 f0 and 9.41 f0 at -14 and -20 dB; brush noise BP 4 kHz Q 1 at -24 dB x s; at start/stop add a relay click (modal 2.1 kHz T60 8 ms) and a thunk (sine 90 Hz 25 ms). Add a slow "load" amplitude noise (LP 4 Hz, depth 15 %). Stick-slip creak for hydraulic joints: pulse train with random inter-pulse time 3 to 15 ms whose rate follows speed, each pulse feeding a body resonance; Farnell's creak: stick-slip pulses into a 6-band BP bank (62.5, 125, 250, 395, 560, 790 Hz, Q 1 to 3) then 8 comb resonators with delays 16, 10.12, 7.14, 5.48, 8, 6.27, 5.06, 4.52 ms (feedback 0.05), HP 125 Hz [S1-door]. For a metal joint move all frequencies up x3 (our judgement).
Hexapod footfall: heavy thud (sine 70 to 35 Hz 120 ms + LP noise 300 Hz 80 ms) + metal ring (bar ratios [S26], f1 160 to 300 Hz, T60 250 to 500 ms) + hydraulic hiss (noise HP 3 kHz 150 ms) + servo burst 80 to 150 ms BEFORE the contact (leg moving) at 60 % level. Legs alternate in a tripod gait: six leg events per cycle in two phases; stagger the 3 legs of a phase by 0 to 25 ms. (Gait structure is our judgement.)
Turret: slew motor as servo with higher base (300 to 1200 Hz) and short bursts; lock-on = relay click + rising servo whine (no beeps, see 3.11); fire = rifle-like recipe with shorter low end and a mechanical ratchet (Farnell: 8-tap delay chain 1 to 8 ms retriggered 1 to 3 times [S1-guns]); spin-down: pitch fall of the slew tone over 400 ms.

### 3.10 Multirotor drone (hover drone)
Physics to copy: sound = blade-pass tone (BPF = rev/s x number of blades) and many harmonics, rotor-airframe interaction gives high-amplitude BPF harmonics (NASA quadcopter wind-tunnel report seen only as a search snippet, so treat as soft evidence), and the "buzz" of small rotors is intensity modulation of high-frequency noise at the blade-pass rate, strongest when the observer is slightly below the rotor plane (about -20 degrees below the plane in the hover measurement) [S23]. Multirotor broadband modulation depends on phase offsets between rotors (search snippet, Gan et al. 2025; not opened).
Recipe (our judgement over the above):
- Per rotor i (4 or 6 rotors): rpm_i = rpm_0 (1 + e_i), e_i in +-0.5 to 2 % per rotor, plus slow random wander +-0.3 % (LP 0.5 to 2 Hz noise). BPF_i = rpm_i/60 x 2 blades. Typical small drone BPF 130 to 330 Hz (target).
- Tonal: harmonics k = 1..10 of BPF_i with amplitude 1/k^1.2 and random phases; the beating between the four rotors at |BPF_i - BPF_j| (1 to 8 Hz) is the signature "wobble"; do NOT lock rotors in phase.
- Noise: white noise through BP 1.5 to 6 kHz (Q 0.7) with amplitude multiplied by (1 + m cos(2 pi BPF t + phase_i)) with m = 0.3 to 0.6 per rotor [S23]; HP 800 Hz overall.
- Motor whine: sine (or band-limited saw) at 1.2 to 3.4 kHz proportional to rpm, -24 dB, slightly FM'd.
- Control response: thrust changes scale rpm +-10 % over 120 to 300 ms, which pitch-bends all tones together (this is what sells a hovering drone shifting position). Use pitch as an AI-state cue: patrol 0.9 x, alert/attack 1.1 to 1.25 x.
- Doppler: f_heard = f_src c/(c - v_r) with c = 343 m/s; for a drone at 15 m/s receding this is -4 %. The mixer already applies Doppler; ensure the tonal loop is resampled by the voice rate, not re-synthesised.
- Loop construction: the existing integer-cycle steady-state extraction needs ALL BPFs to share a common period within the loop; choose rotor frequencies as integer multiples of 1/loop_length (e.g. 4 s loop: 0.25 Hz grid) so beating is periodic: rotor BPFs such as 190.00, 191.75, 193.50, 189.25 Hz. Acceptable because the beat (0.25 to 4 Hz) is musical-time-like; add the noise part with a long loop crossfade (the code does this).
Farnell helicopter model for the low "chop" version: blade pulse shaped by an asymmetric curve, two comb delays 10 and 20 ms feedback 0.7 and 0.5, tail rotor noise through a VCF Q 6 swept by an oscillator (x500 + 100) [S1-heli].

### 3.11 Enemy alerts and UI
Concern: alerts that sound like game beeps (cartoonish). Rules from our judgement: (1) alerts are mechanical events with a rise, not a melody: servo spin-up (3.9), relay click, a data chirp. (2) Pitch intervals avoid obvious musical thirds/fifths. (3) Each enemy has a distinct spectral identity: drones high (2 to 6 kHz chirp with air/noise), walker low and heavy (a 90 to 160 Hz hydraulic groan plus 1 kHz relay), turret dry mechanical. (4) Duration 250 to 700 ms. Data chirp: square wave through BP at 1.2 to 3.2 kHz, stepped in frequency every 35 to 70 ms over 3 to 6 steps (non-monotonic order), amplitude 30 ms envelopes, mixed with a ring-modulated noise at 15 % level.
UI: short and dry, 8 to 60 ms; modal clicks (1.5, 2.9 kHz T60 12 ms), no reverb send, no pitch randomisation larger than 2 %; level about -25 LUFS equivalent (the code's -25 target); hit marker = bright 2.4 kHz click (the code) is OK; a sub-bass tick 60 ms at 90 Hz under kills avoids being tinny (our judgement).

### 3.12 Variation budget: how much is enough
No source quantifies this (Ortega and Russom say "multiple variations" and to shift layer timing slightly to change perceived size [S25][S24]); numbers below are our judgement and should be verified by repeated-listening tests (section 7.4).
- Gunshots (heard 5 to 10 times per second in bursts): 4 to 6 variants, built by layer permutation not just pitch: choose 1 of 3 bodies x 1 of 3 energy layers x 1 of 4 tails x mech click; layer offsets +-0.7 ms; thump/sub pitch +-3 %; transient shape unchanged (the click is what identifies the gun). With 3 x 3 x 4 = 36 combinations, never repeat a pair within 3 shots.
- Footsteps: 6 to 8 per surface per foot, pitch +-2.5 %, LP +-12 %, level +-2 dB, grain seeds random every step.
- Impacts: 3 to 4 variants + continuous randomisation of mode gains and energy-based mapping (physics gives free variation; this is the real strength of modal models).
- Explosions: 3 variants (debris pattern seed, sub pitch) x 3 distance bands.
- Looped ambience: long (24 s) or layered with independent loop lengths (e.g. 17 s, 23 s, 31 s co-prime lengths) so the combined pattern never repeats audibly.
- Rule of thumb: randomise the parts that listeners do not use to identify the sound (grains, decay of tails, minor modes) and keep the identity cues (transient click spectrum, main body pitch within +-3 %) stable.
- Avoid "machine gun effect": no two identical samples back to back, and make intervals between footsteps / shots jittered +-3 % (humanisation).

### 3.13 Environmental audio: dry desert wind, air tone, distant machinery, creaks, emitters
Wind synthesis (basis [S1-wind]; our adaptations):
- Control signal W(t) in 0..1: slow swell (0.1 Hz sine, Farnell's `windspeed`: (osc 0.1 + 1) x 0.25), plus "gust" = noise LP 0.5 Hz twice (gain 50 in his scaling, shaped by (x+0.5)^2 - 0.125) plus "squall" = noise LP 3 Hz twice, gated above a 0.4 threshold; sum, clip to 0..1 [S1-wind]. In our bank: W is the shared modulator from the existing periodic LFO sets (period 24 s).
- Bands driven by W (Farnell wind4, centre/Q): buildings BP 800 Hz Q 1; doorways BP 400 Hz Q 40 and BP 200 Hz Q 40 each with ~20 to 80 Hz amplitude flutter ("howl through gaps"); wires/branches VCF 1000 Hz Q 60 centre 1000 + 1000 W; leaves HP 200 + LP 4000 [S1-wind]. Delay taps 0, 100, 300, 500, 900, 3000 ms decorrelate bands, giving spatial movement [S1-wind].
- Dry high-desert adaptation (our judgement): there are no leaves and few wires. Use (1) a low bed: pink noise LP 400 to 900 Hz, 12 to 24 dB/oct, level follows W^1.5; (2) edge/howl resonances: 2 to 3 high-Q band-passes (Q 30 to 60) at 220 to 700 Hz (cliff edges, pipe ends, doorways), centre rises with W by 20 to 60 %, level follows W^3 (only in gusts); (3) a faint high whistle band 1.6 to 2.4 kHz Q 40 at -30 dB, rare; (4) sand hiss: noise BP 3 to 6 kHz at -26 dB below the bed level, level follows W^2.5, with slow texture (grain/crackle at 20 to 60 Hz); (5) total spectrum falls ~12 dB/oct above 2 kHz. The existing loop has pink-noise energy right to the top of the spectrogram; apply a final 4-pole LP at 3.5 kHz on the bed to fix that, and put the sand hiss only in the gust path.
- Stereo: render bands with different Haas delays (0 to 15 ms) and decorrelated noise per channel; do not pan mono.
- Air tone / room tone: low rumble 30 to 80 Hz at -40 dB (distant air movement) is cheap; avoid beating hums.
Distant machinery: low-level (-35 LUFS) periodic mechanical: pump thump at 0.8 to 1.4 Hz (LP 120 Hz noise burst 60 ms), compressor drone 50 to 60 Hz with harmonic stack, rare relay clacks and metal groans; send most of it to the reverb with a strong LP (distance model) so it sounds far. The existing 60 Hz mains stack (60/120/180/240/360 Hz, with sub 38 Hz) is plausible for a "humming transformer"; verify there is no unpleasant exact 60 Hz tone on laptop speakers (needs listening).
Metal creaks (thermal contraction at dusk, wind on loose panels): stick-slip train (3.9) with slow rate 2 to 8 Hz glide, body bank 300 to 1500 Hz Q 20 to 40, one every 8 to 40 s random, directional (placed on prop positions), amplitude -28 LUFS.
One-shot emitters (our judgement): Poisson scheduler with minimum gap 4 to 15 s per emitter class, position randomised on a ring 15 to 120 m from the listener, level and LP from the distance model, never repeat the same variant twice in a row. Classes: metal tick (cooling), distant thunk (heavy door 200 m away), wind-blown debris skitter (grain cloud 400 ms), pipe whistle gust, loose cable slap (modal 400 Hz 150 ms), drone-in-distance pass-by (very rare). "Cicada-free emptiness" means NO bed of insects; silence-with-wind is the target so the machinery and events stand out; do not fill with noise.

## 4. DSP reference

### 4.1 Biquad (RBJ cookbook) [S2]
Definitions: A = 10^(dBgain/40) (peaking and shelves only); w0 = 2 pi f0/Fs; alpha = sin(w0)/(2Q) (Q form);
BW form alpha = sin(w0) sinh( (ln2/2) BW w0 / sin(w0) ); shelf-slope form alpha = (sin(w0)/2) sqrt( (A+1/A)(1/S - 1) + 2 ).
Transfer function H(z) = (b0 + b1 z^-1 + b2 z^-2)/(a0 + a1 z^-1 + a2 z^-2); divide everything by a0 before running.
Let c = cos(w0), s = sin(w0).
- LPF: b0 = (1-c)/2, b1 = 1-c, b2 = (1-c)/2; a0 = 1+alpha, a1 = -2c, a2 = 1-alpha.
- HPF: b0 = (1+c)/2, b1 = -(1+c), b2 = (1+c)/2; same a.
- BPF constant skirt (peak gain = Q): b0 = s/2, b1 = 0, b2 = -s/2.
- BPF constant 0 dB peak: b0 = alpha, b1 = 0, b2 = -alpha.
- Notch: b0 = 1, b1 = -2c, b2 = 1.  Allpass: b0 = 1-alpha, b1 = -2c, b2 = 1+alpha, a as above (b and a mirror).
- Peaking EQ: b0 = 1+alpha A, b1 = -2c, b2 = 1-alpha A; a0 = 1+alpha/A, a1 = -2c, a2 = 1-alpha/A.
- Low shelf: b0 = A((A+1) - (A-1)c + 2 sqrt(A) alpha); b1 = 2A((A-1) - (A+1)c); b2 = A((A+1) - (A-1)c - 2 sqrt(A) alpha); a0 = (A+1) + (A-1)c + 2 sqrt(A) alpha; a1 = -2((A-1) + (A+1)c); a2 = (A+1) + (A-1)c - 2 sqrt(A) alpha.
- High shelf: b0 = A((A+1) + (A-1)c + 2 sqrt(A) alpha); b1 = -2A((A-1) + (A+1)c); b2 = A((A+1) + (A-1)c - 2 sqrt(A) alpha); a0 = (A+1) - (A-1)c + 2 sqrt(A) alpha; a1 = 2((A-1) - (A+1)c); a2 = (A+1) - (A-1)c - 2 sqrt(A) alpha.
Notes (our judgement): use f0 < 0.45 Fs; for sweeping filters (wind, explosion burst, crack) prefer the TPT SVF below, because changing biquad coefficients every sample can glitch; for static EQ/head-shadow biquads are fine. Higher-order slopes: cascade 2-pole sections with Butterworth Qs (4-pole: Q 0.5412 and 1.3066; 6-pole: 0.5176, 0.7071, 1.9319; standard Butterworth values, our knowledge not from a fetched source).

### 4.2 TPT / zero-delay-feedback state-variable filter [S4]
Prewarp: g = tan(pi fc / Fs). Damping R = 1/(2Q) (R = 0.5 -> Q = 1; self-oscillation at R -> 0). The structure uses two integrators with states s1, s2.
Per sample, input x (equations as given in [S4] section 4.4):
- d = 1 / (1 + 2 R g + g^2)
- HP = (x - (2R + g) s1 - s2) d
- v1 = g HP;  BP = v1 + s1;  s1 = BP + v1
- v2 = g BP;  LP = v2 + s2;  s2 = LP + v2
Notch = HP + LP; peak = LP - HP; allpass = x - 4R BP (our derivation, verify). Output normalised band-pass: 2R BP gives unit peak gain.
Parameter smoothing: g and R can be changed every sample without clicks (the structure is stable under modulation); recompute g only every 8 to 32 samples and interpolate (the existing code recomputes every 16 to 32) (our judgement).
1-pole TPT low-pass [S4]: G = g/(1+g); v = (x - s) G; y = v + s; s = y + v. High-pass = x - y. This is the best smoother for control signals and the head-shadow one-pole (section 4.9).
Q for resonant "whistle" bands: Q 30 to 60 with an SVF is stable; scale input by 2R (about 1/Q) to keep level (our judgement).

### 4.3 Anti-aliased oscillators
- Naive saw aliases audibly above ~1 kHz at 48 kHz without correction (our judgement). Use PolyBLEP: after computing the naive waveform from phase t in [0,1) with increment dt = f/Fs, add a polynomial residual near each discontinuity.
- 2-point (first-order Lagrange) PolyBLEP residual [S11 Table I]: with fractional position d in [0,1) from the sample after the step: residual = d^2/2 on the interval [-T, 0) and d^2/2 + d - 1/2 on [0, T) (the table's form, unit step; multiply by the step height). The widely-used code form scales this by 2 for a saw step of height 2: for t < dt: u = t/dt; r = u + u - u^2 - 1; for t > 1 - dt: u = (t - 1)/dt; r = u^2 + u + u + 1; saw = 2t - 1 - r (our restatement of the standard 2-point form; verify sign by plotting a 5 kHz saw).
- Higher quality: 4-point (third-order Lagrange) PolyBLEP: the polynomial residuals are in [S11] Table III (four spans, quartic in d; 2-point is Table I). The signs did not survive text extraction, so copy them from the paper rather than from here. [S11] also reports that the higher-order PolyBLEPs push aliasing below the hearing threshold up to higher fundamentals than the 2-point version (figures 9 and 10 there); for a game 2-point is adequate for pads and bass below ~2 kHz fundamental, use 4-point for lead/arp saws (our judgement).
- Pulse/square: sum two PolyBLEP saws or add residuals at both edges; triangle: integrate a PolyBLEP square with a leaky integrator (our judgement). Hard sync and minBLEP: not sourced (Brandt paper NOT READ); do not need them.
- Wavetable alternative: mip-mapped single-cycle tables per octave band (2048 samples) built by additive synthesis limited to < Nyquist (our judgement; cheaper for supersaw).
- Oversampling for waveshapers: run tanh/clip at 2x or 4x (half-band FIR 31 to 63 taps), because a drive of 3 on a 1 kHz tone creates harmonics well above 24 kHz that fold back (our judgement). For kick/thump shapers below 400 Hz aliasing is not audible at drive < 4.

### 4.4 Envelopes
- Exponential decay per sample: e[n] = e[n-1] * exp(-1/(tau Fs)); T60 = 6.91 tau. Linear ramps for attacks of < 3 ms; for 10 to 100 ms attacks use a raised-cosine (smooth start) (our judgement).
- Percussive "boing" envelope: attack 0.2 to 2 ms linear, decay exponential; avoid a discontinuity at the end: fade the last 5 ms.
- Farnell uses power-law decays: a line from 1 to 0 raised to pow 2 to 6 for tight "snap" tails [S1-expl][S1-motor] (e.g. motor speed envelope pow 6). Shape = x^k, k 2 to 6 for slower start.
- Pitch envelopes for drums/thumps: f(t) = f_end + (f_start - f_end) exp(-t/tau_p) with tau_p 5 to 40 ms. Reid: a kick's pitch moves only about 10 % / "a couple of semitones" in the analog model while amplitude moves 100 % [S21]; the existing 185 to 66 Hz thump falls 1.5 octaves, which is a "tom/zap", not a kick; for punch use 1 to 2 octaves ONLY at the click stage (first 15 ms) (our judgement).

### 4.5 Noise colours
- White: uniform PRNG (xorshift) in [-1,1]; remove DC.
- Pink (-3 dB/oct): filtered white (3 to 5 parallel first-order sections) or Voss-McCartney; the exact coefficients are in musicdsp archives (NOT READ). The existing Pink in noise.rs is fine; check slope by FFT (section 7: slope -3 dB/oct +-0.5 over 50 Hz to 10 kHz).
- Brown/red (-6 dB/oct): integrate white with a leaky integrator (pole 0.998 at 48 kHz) then high-pass at 20 Hz; for rumble.
- Blue/violet: differentiate white (+3 and +6 dB/oct) for hiss.
- Band-limited noise for wind: pink or white through 2nd-order SVFs, Q 0.7 to 4 for broad, 20 to 60 for whistles.
- Crackle: Poisson trigger (probability r/Fs per sample), each event a 1 to 10 ms exponentially decaying noise burst with random amplitude (PhISEM particle) [S8].

### 4.6 FM basics, Karplus-Strong, waveguides, modal banks
- FM: y = sin(2 pi fc t + I sin(2 pi fm t)); sidebands at fc +- k fm with amplitude J_k(I); inharmonic when fc/fm is non-rational (metal, bells); index decaying with time gives a bright start (our knowledge, standard). Use for energy zaps and metal strikes; keep I <= 6 at fc < 3 kHz to limit aliasing.
- Karplus-Strong [S3]: a delay line initialised with (low-passed) noise, looped through a lossy one-zero filter (average of two adjacent samples). The initial noise sets displacement/velocity; low-passing the noise acts like a dynamics control (brighter when louder) [S3]. Pitch f = Fs / (L + 0.5) for the 2-point averager (our knowledge: averager delay = 0.5 sample). Use for tube/hollow resonances (launcher), plucked metal (wire), not for sand.
- Digital waveguide basics [S3]: an ideal string/tube is two delay lines; losses lumped at one point as a one-zero filter [S3]. A tube resonator excited by noise = comb filter with delay L = Fs/f.
- Modal resonator per mode (2-pole, impulse-invariant style; our derivation): y[n] = 2 r cos(theta) y[n-1] - r^2 y[n-2] + b x[n]; theta = 2 pi f/Fs; r = 10^(-3/(T60 Fs)) = exp(-6.91/(T60 Fs)); b = amplitude * sin(theta) for unit-sine impulse response scaling. Cost 3 mults per mode per sample; 8 to 24 modes per object is plenty (S7 found only ~10 of 50 modes significant for a wok [S7]).
- Mode tables: uniform free-free bar frequency ratios 1 : 2.756 : 5.404 : 8.933 (search snippet values 2.756/2.76/2.765, 5.404/5.40/5.423, 8.933/8.93/8.99 differ slightly between sources) [S26]; marimba bars are arch-cut so partials 1 : 4 : ~10 [S26]; the circular-plate, cylindrical-shell and bell tables were NOT found in a primary source (section 8): the code's METAL_RATIOS/PLATE_RATIOS are therefore unverified. For plates and shells use random ratios in 1 to 12 (stretch ~1.0 to 1.2 per octave) and let T60 fall with f (our judgement).
- Mode amplitudes: a_n random in [0.3,1] for hit location variation, scaled 1/(1 + 0.3 n) for natural rolloff; for sensible brightness set mode 1 near -6 dB rel strongest (our judgement).

### 4.7 Granular and PhISEM
Granular synthesis (our knowledge): grain = short windowed segment (Hann, 1 to 30 ms), scheduled stochastically; for sand/gravel use synthetic grains (noise bursts through a resonator) rather than samples. PhISEM [S8]: per sample, random number < N -> add energy to a decaying state; output = state x noise -> 2nd-order resonator (r 0.7 to 0.99, f 1 to 11 kHz). Energy of all particles is kept in ONE exponential state (the sum of identical-time-constant exponentials is an exponential) so no per-grain bookkeeping is needed [S8]. Control: N scales with number/speed of particles, state energy added on each collision scales with the system's kinetic energy; the control envelope comes from the step envelope (8-breakpoint) [S8].

### 4.8 Air absorption (ISO 9613-1) [S12]
Total absorption alpha (dB/m) = alpha_cr + alpha_vib,O + alpha_vib,N.
- alpha_cr = 1.60e-10 (T/T0)^0.5 f^2 / (pa/pr)    (classical + rotational)
- alpha_vib,X = (alpha lambda)_max,X (f/c) 2 (f/fr_X)/(1 + (f/fr_X)^2)
- (alpha lambda)_max,X = (2 pi/35) (10 log10 e^2) X_X (Theta_X/T)^2 exp(-Theta_X/T), with Theta_O = 2239.1 K, Theta_N = 3352.0 K, X_O = 0.209, X_N = 0.781
- c = 343.2 (T/T0)^0.5 ; T0 = 293.15 K ; pr = 101.325 kPa ; T in kelvin
- fr_O = (pa/pr) (24 + 4.04e4 h (0.02 + h)/(0.391 + h)) Hz
- fr_N = (pa/pr) (T/T0)^-0.5 (9 + 280 h exp(-4.170 [(T/T0)^(-1/3) - 1])) Hz
- h (molar water vapour %) = hr (psat/pr)/(pa/pr); psat/pr = 10^C with C = -6.8346 (T01/T)^1.261 + 4.6151, T01 = 273.16 K; validity -20 to +50 C, 10 to 100 % RH, 50 Hz to 10 kHz [S12].
Our check of the formula gave the table in 3.4. Implementation for the game (our judgement): precompute alpha for six bands (125, 500, 1k, 2k, 4k, 8k) at the desert reference (30 C, 15 % RH: 0.8, 3.3, 6.5, 18.6, 64.1, 214 dB/km). Per voice at distance d (km): required loss L_f = alpha_f d in each band. Realise it as a gentle high-frequency slope (a single one-pole low-pass is too crude: it cannot give 6 dB at 4 kHz and 21 dB at 8 kHz at once): high shelf at 3 kHz with gain -L_4k (clamped to -30 dB) plus a one-pole low-pass at 20 kHz / (1 + d/150) (so a 300 m source is ~6.7 kHz) (our judgement). Example d = 300 m: loss at 2 kHz 5.6 dB, 4 kHz 19 dB, 8 kHz 64 dB (clamped by the shelf and LP). The existing 20 kHz/(1 + d/45) with a 700 Hz floor is about 3x darker than physics at the same distance: at 100 m it gives ~6.2 kHz; physics at 100 m dry-desert gives only ~6 dB at 4 kHz, ~21 dB at 8 kHz. Verify by listening whether the current curve feels muffled.

### 4.9 Head model constants (Brown-Duda) [S6]
Verified from the extracted text: average adult head radius a = 8.75 cm; speed of sound ~343 m/s; the head-shadow corner relates to radius by w0 = c/a (about 624 Hz for 8.75 cm: 343/0.0875 = 3920 rad/s = 624 Hz); head shadow is a single-pole, single-zero minimum-phase filter cascaded with a delay giving ITD; the pole is fixed and the zero position depends on the angle of incidence; the filter gives a 6 dB HF boost at the ear facing the source and a cut at the shadowed ear; at low frequencies it adds a group delay that makes the total low-frequency delay ~50 % greater than the Woodworth value [S6].
Equations (recalled from the paper because the extraction lost the glyphs; verify against Eq. 2 to 5): Woodworth-Schlosberg ITD for azimuth theta measured from the median plane, |theta| <= 90 deg: ITD = (a/c)(theta + sin theta) (radians); for sources behind use the mirrored front angle (pi - theta). At 90 deg: (0.0875/343)(pi/2 + 1) = 0.66 ms (our arithmetic). Head shadow with theta_i the angle of incidence between the ray to the source and the ray to that ear: H(w) = (1 + j alpha(theta_i) w/(2 w0)) / (1 + j w/(2 w0)); alpha(theta_i) = (1 + alpha_min/2) + (1 - alpha_min/2) cos(theta_i x 180 deg / theta_min) with alpha_min = 0.1 and theta_min = 150 deg (recalled; the paper says these values give a fairly good approximation of Rayleigh's sphere response).
Digital realisation via the bilinear transform (our derivation): H(s) = (alpha s + 2 w0)/(s + 2 w0) with s = K (1 - z^-1)/(1 + z^-1), K = 2 Fs gives b0 = (K alpha + 2 w0)/(K + 2 w0), b1 = (2 w0 - K alpha)/(K + 2 w0), a1 = (2 w0 - K)/(K + 2 w0). Evaluate once per voice per control update; with alpha < 1 (shadow) the filter is a high-frequency cut of up to 20 dB (1/alpha = 10 at alpha_min). The existing damping depends on line length; keep that. For outdoor spaces the HF decays much faster (air absorption + no hard parallel surfaces): RT60_hi about 30 to 50 % of RT60_lo.
- Modulation: slowly modulate 2 to 4 of the delay lines +-8 to 20 samples at 0.2 to 1.5 Hz with an interpolated read (linear or allpass); Dattorro modulates two tank taps with an excursion of 16 samples at his 29761 Hz sample rate [S5], i.e. ~0.5 ms; modulation breaks up metallic ring.
- Diffusion: input allpass diffusers (Schroeder) with gain 0.5 to 0.7 and delays 5 to 40 ms (existing 4 allpass at g = 0.5). Dattorro's plate: input diffusion 1 = 0.75, input diffusion 2 = 0.625, decay diffusion 1 = 0.70, decay diffusion 2 = decay + 0.15 clamped to [0.25, 0.50], decay = 0.50, bandwidth (input one-pole) = 0.9995, damping = 0.0005, tank modulation excursion 16 samples [S5 Table 1]. Output = taps summed with factor 0.6 and alternating signs from 2 tank nodes [S5 Table 2], giving decorrelated L/R.
- Pre-delay 0 to 20 ms for outdoor. Ground reflection arithmetic (our computation): source and ear both 1.6 m high, 20 m apart: direct 20.00 m, reflected sqrt(20^2 + 3.2^2) = 20.26 m, extra delay 0.26 m / 343 = 0.75 ms; at 8.4 m (the Maher test geometry [S9]) 3.2 m/8.4 m gives ~0.6 m extra, i.e. ~1.7 ms (measured ground reflections there were ~2 ms after the direct blast, 21 vs 23 ms [S9]). So ground reflections are 1 to 3 ms comb filters, not separate echoes.
- Do not use convolution (not available).
Dattorro plate in brief: bandwidth LP -> 4 input allpasses (diffusion) -> a figure-eight "tank" of two branches each with a modulated allpass, a delay, a damping low-pass, a decay gain, another allpass and delay, cross-fed to the other branch; reverb time controlled by the single decay coefficient; taps output [S5]. A lower-CPU alternative to a second FDN if the engine needs a "close" reverb.

### 5.2 Outdoor spaces: slapback and echoes off cliffs (image-source with a few reflectors)
How real outdoor gunshots work: direct blast + ground reflection (within a few ms) + reflections off nearby surfaces + sparse distant echoes; reverberation is a small part except near large structures [S9]. Maher uses a compound image-source model with direction-dependent source level, reflection coefficients, and distance/atmospheric attenuation to get the arrival list [S9 Table 1: image sources with delays and amplitude factors, e.g. 15 m listener distance, hard walls absorption 0.05]. Practical game recipe (our judgement built on that idea):
- Maintain a per-level list of 2 to 6 "reflectors" (cliff faces, large buildings, a mesa wall) each with a distance D_i from the player (measured by raycasts at runtime or baked per zone). For a shot at the player's position, echo i arrives after t_i = 2 D_i / c (c = 343 m/s): D = 60 m -> 350 ms; 120 m -> 700 ms; 300 m -> 1.75 s. Amplitude = (1/(2 D_i/ r_ref)) x reflection coefficient 0.5 to 0.8 (hard rock), LP cutoff from ISO absorption over 2 D_i (3.4 table: at 2D = 240 m, 4 kHz loses ~15 dB dry desert).
- Each echo is a delayed, low-passed, decorrelated (smeared by 3 to 6 short allpasses 5 to 25 ms so it is not a clean copy) version of the dry gunshot, panned toward the reflector azimuth.
- The ground reflection: delayed 1 to 3 ms with LP 6 kHz and slight comb; helps "outdoor" colour. Implement as part of the voice (a 2-tap early reflection).
- Reflector echoes only for LOUD events (weapons, explosions). Implementation: voice flag `echo_send`; echo bus = a multi-tap delay (up to 6 taps, 2.5 s buffer) with per-tap LP, gain, pan.
- Shots near walls or inside buildings: switch tails to room reverb (zone) and drop echo taps.
- Sound designers fake outdoor tails with swappable tail assets indexed by environment (indoor, outdoor, distance) played after the shot [S25][S28]; our design is the procedural equivalent: echo taps + reverb send.

### 5.3 Zones: reverb selection and crossfades (our judgement)
Zones (target parameters; RT60 low/high in s, pre-delay ms, wet/dry send, early-reflection taps):
| zone | RT60 (125 Hz / 4 kHz) | pre-delay | send | notes |
|---|---|---|---|---|
| open mesa | 0.9 / 0.3 | 5 | -22 dB | echo taps (5.2), FDN only for diffuse background |
| between buildings/canyon | 1.2 / 0.5 | 8 | -16 dB | echo taps at 15 to 60 m, stronger early reflections |
| large hangar (concrete/metal) | 3.0 / 1.4 | 12 | -12 dB | long, metallic: modulation low, HF damping medium |
| small room/bunker | 1.1 / 0.6 | 4 | -10 dB | dense early reflections (6 taps 5 to 25 ms) |
| tunnel/pipe | 2.2 / 0.9 | 10 | -10 dB | comb-ish: add a 25 to 40 ms flutter |
Crossfade: keep two FDN instances (existing: open and room); on zone change crossfade send levels over 0.8 to 2 s (equal power) and slew RT60/damping parameters over 1 to 3 s; avoid parameter changes on live delay lines faster than ~0.3 s^-1 (clicks) (our judgement). Run the old and new parameter sets in parallel during the fade if a single instance is shared.
Per-emitter zone: sources inside another zone than the listener send to THEIR zone's reverb with attenuation through the connecting portal (cheap: use the listener's zone wet send for everything and shift by the source's zone offset) (our judgement).

### 5.4 Occlusion, obstruction and distance models
- Distance gain: inverse distance (6 dB per doubling) beyond a reference distance d_ref (1 m for small sources, 5 to 15 m for weapons/explosions: a louder source has a larger reference) (our judgement).
- Air absorption: 4.8 (per-voice low-pass + shelf).
- Obstruction (direct path blocked, but the sound passes around): LP cutoff 20 kHz down to 1.2 to 2.5 kHz and gain -3 to -9 dB (our judgement), smoothed over 100 to 250 ms so it does not zipper; keep reverb send unchanged (it comes from the room, not the direct path).
- Occlusion (sound passes THROUGH a wall): LP 500 to 1200 Hz, gain -10 to -25 dB depending on material (thin metal panel -12 dB, concrete -25 dB), reverb send also reduced by half (our judgement).
- Raycast fraction: cast 3 to 5 rays source-to-listener (centre + offsets); occlusion amount = fraction blocked; update at 10 to 15 Hz per source; smooth.

### 5.5 Spatialisation without HRTF data
Components in order (existing: pan, ITD, head shadow; add: elevation, front/back, near-field, shoulder):
- ITD: Woodworth (4.9) a = 8.75 cm, max ~0.66 ms (our arithmetic: (0.0875/343)(pi/2 + 1) = 0.66 ms); implement as fractional delay on the far ear only.
- Head shadow: one-pole one-zero IIR per ear (4.9), angle theta_ear between source direction and ear axis.
- Elevation (pinna): add to each ear a notch/comb: out = x + rho x(n - D(elev)) with D from 100 to 300 us (4.8 to 14.4 samples at 48 kHz) across elevation -40 to +60 degrees and rho = -0.5 to 0.5 (negative rho yields a notch at f = 1/(2 D) (0.1 ms -> 5 kHz, 0.3 ms -> 1.7 kHz); Brown-Duda's pinna events delay range 100 to 300 us [S6]; our implementation: one reflection with D(elev) = 100 us + 200 us x (elev+40)/100, rho = -0.4. Mark as judgement: it is a simplification of 6 events/12 taps [S6]. Also tilt: sources above get +1 to +3 dB at 6 to 10 kHz and below get -2 dB (rough).
- Front/back: sources behind: LP shelf -3 to -6 dB above 4 kHz and a slight 2 kHz dip (pinna shadow) (our judgement); with the pinna notch changing as above the front/back becomes distinguishable only mildly; H/V head rotation (the player turning) resolves ambiguity: keep the listener orientation smooth and instantaneous.
- Shoulder reflection: a delayed copy at 0.4 to 1.2 ms for sources above (Brown-Duda note shoulder echoes vary significantly with azimuth but listening tests found them less important for elevation; they omitted them) [S6]: skip.
- Near field (< 1 m): boost the ILD: low-frequency boost of 3 to 6 dB at the near ear and extra attenuation at the far ear when d < 1 m (the physical range dependence is documented by Duda & Martens, NOT READ; our judgement).
- Headphones vs speakers: for speakers keep ITD/head shadow weak: scale by 0.5 (crosstalk reduces them; mix 20 to 30 % of the opposite channel with 0.25 ms delay and -6 dB; our judgement). For headphones full strength and optional crossfeed of 10 to 20 % at -8 to -10 dB with a 700 Hz LP (Bauer/Meier-style crossfeed; our judgement, no source) to reduce fatigue.
- Brown-Duda evaluated azimuth by listening informally and elevation by matching tests; localisation had "little sense of externalisation" for anechoic HRTFs, since room reverberation is a distance cue [S6]: therefore always give a source a dry/wet balance and early reflection, never anechoic.

### 5.6 Doppler implementation
f_heard = f_src * (c + v_listener_toward)/(c - v_source_toward) with c = 343 m/s along the line of sight; implement as the voice's playback-rate multiplier with smoothing: the rate target changes at 60 Hz sim ticks, slew to it with a 1-pole of 20 to 50 ms time constant (sub-sample fractional reading with the Hermite resampler); clamp the rate to 0.8 to 1.25 (our judgement); do not apply Doppler to UI or very short events (< 150 ms); apply to drones, grenades, bullets and projectile whooshes. Update delay line propagation (d/c) only for events > 30 m away (arrival delay), otherwise skip (our judgement; the engine already has propagation delay).

### 5.7 HDR audio and priority/voice culling
- DICE HDR [S16][S17]: loudness at the listener position is measured and ALL sources are scaled with a sliding window mapping virtual-world loudness to living-room loudness; slides list 135 dB and 95 dB as the window ends (about 40 dB range; the labelling is an inference from the slide text) [S16]; sounds above the threshold push quieter ones down and the relative levels of the loudest are preserved; soft sounds become inaudible while loud ones play; works on logical loudness values, not the waveform, and "sometimes sounds like compression"; designers tag assets with dB SPL values, which also act as priorities [S16][S17]. Warnings: too-fast window motion causes colouration and pumping; authors often must tweak SPL values far from real; a safer path is to start from a traditional mix and push a few sounds above the threshold gradually [S17]. Priority is based on loudness [S16].
- Our adaptation (our judgement): maintain `hdr_ref_db` = max over active voices of (voice loudness dB_SPL_tag - distance attenuation); bus attenuation for non-dominant sources = clamp(hdr_ref_db - window_top, 0, 30) dB scaled by a smooth release of 400 to 1200 ms and attack of 10 to 40 ms. Explosion tagged 120, rifle 105, footstep 60, wind 45, drone 70. This gives a built-in ducking of ambience/footsteps under gunfire and explosions without hand-authored sidechains.
- Voice management: 48 real voices + virtual voices (existing). Audibility score = tagged loudness (dB) + gain (dB) - distance attenuation + priority bias + age bonus (new voices get +6 dB for 100 ms so that onsets are not stolen); steal the lowest; never steal the player's weapon or voice-critical alerts. Overwatch used an "importance" value per source type in the mix [S29, snippet only].
- Sidechain ducking (existing buses): duck ambience/music -6 to -10 dB under explosions (attack 5 ms, release 800 ms), -2 to -4 dB under rifle fire (attack 5 ms, release 250 ms); duck footsteps -4 dB under weapons; music -3 dB when the player's weapon fires and -9 dB during explosion (our judgement).

### 5.8 Loudness targets, buses, dynamics (our judgement unless tagged)
- Broadcast reference: -23 LUFS integrated, true peak <= -1 dBTP [S13]. For a game aim integrated -20 to -16 LUFS in combat scenes (the existing 40 s scenario is -19.8 LUFS), -26 to -22 LUFS in quiet exploration (wind + footsteps + hum), true peak <= -1 dBFS after the limiter.
- Per-sound targets (LUFS-style per-clip, relative to scenario): explosion close -14, rifle -16, scattergun -15, launcher -16 (existing), impacts -22, footsteps -27, drones -29, wind -32, hum -34 (existing). These give a 16 dB spread between ambience and weapons, which keeps ambience audible in lulls but not in combat; for weapons the short-term loudness is less than the LUFS number implies because the sound is 0.3 s long (so peaks are the important metric).
- Bus structure: Weapons (player), Weapons (enemy), Explosions, Impacts/Physics, Footsteps, Enemies (voices/machines), Ambience, Music, UI. Master: look-ahead limiter. Send buses: reverb A (open), reverb B (room), echo taps.
- Limiter: look-ahead 96 samples (2 ms) is OK for transient-heavy content; release program-dependent 50 to 200 ms (two-stage: fast 40 ms for peaks, slow 300 ms for sustained); soft-knee clip stage before; true-peak (4x oversampling) detection for the ceiling; check that gain reduction on a single explosion is < 4 dB, otherwise the individual sound normalisation is too hot.
- Dynamic range: weapons are the loudest, ambience the quietest; keep ambient bed within a 6 dB movement band; do not pump the bed more than 3 dB in a gust-to-calm cycle.
- Fatigue (repeated sounds): shaping the high band: cut 4 to 6 kHz by 1.5 dB per repeated sound beyond 5 in 2 s (a slow "stretch" of repeated transients: attenuate repeated identical transients; our judgement); weapon sustained fire: reduce tail send by 3 dB per 3 shots up to -9 dB (our judgement).

## 6. Adaptive and generative music brief

### 6.1 System design
Evidence from shipped games:
- Halo (GDC 2002): each music "soundtag" has in, loop, out, plus alt_loop and alt_out; loop sections hold several files with weights, of different lengths, so the loop never repeats predictably; designers send start, start_alt, stop; transitions per tag: immediate, cross-fade or wait-for-loop-end; music is used sparingly (more than 80 minutes of music across 20 to 70 hours of play), so there is usually silence; the aim is that the player does not notice the control [S19]. Halo 2 organised parameters in a topic tree ("Guerrilla"); O'Donnell preferred "quantum music" to "dynamic music" (press coverage, not primary).
- No Man's Sky: generative music = a rules layer over a random file player that moves between "literally ambient" background and foreground; the creative decision of foreground/background is made by designers per context [S20].
- DOOM (2016): not read (snippets); heavy distortion, sine/sub plus noise; use as a timbre target only [S31].
Our design (existing clock plus intensity layers; changes are additions):
- Vertical layering: stems = pad, sub-bass, bass pulse, arp, percussion low, percussion high, lead/motif, drone texture. Intensity I in [0,1] computed from game state: threat (enemies alert x proximity), recent damage, recently fired weapon, explosions in last 8 s, time since last combat. Smooth with attack 2 s, release 12 s.
- Hysteresis: layer k active when I > T_k_on, inactive when I < T_k_off with T_off = T_on - 0.12 to 0.15; additionally minimum dwell of 1 bar for adding and 4 bars for removing; one new layer per bar (existing rule) (our judgement).
- Transition quantisation: layer enters on the next BAR line (the existing clock), stingers on the next beat (or 16th for tension hits); exits fade across 1 bar; section changes (calm -> combat) on the next 4-bar boundary or immediately with a "riser + hit" stinger (our judgement).
- Horizontal re-sequencing: sections A (explore: sparse, 60 to 80 bpm feel), B (alert: pulse + sub), C (combat: full), D (post-combat decay: layers fall away, reverb tail). Transitions follow a graph with weights; the harmonic progression continues across layers (the chord clock runs always so any layer can enter).
- Silence: Halo-style long gaps: in explore mode play 40 to 90 s of music then 60 to 180 s of silence (our judgement from [S19]) so the desert ambience carries the world.
- Stingers: one for enemy first-sight (low pitched hit + 1.5 s reverse swell), one for kill streak (none; the game is a sandbox), one for explosion (sub drop quantised).
- Ducking: music ducked under weapons and explosions (5.7).
- Seeded phrase planning (existing): per-bar 16-step patterns drawn from a library of Euclidean rhythms; 4 bar phrase of chords from a progression; mutate one note per bar so loops evolve.

### 6.2 Key, scale, chord progressions (dark synth)
(All our judgement; voice-leading efficiency idea from Tymoczko's work [S32, not read].)
- Keys that sit well on synth pads and sub: D minor (sub notes D1 36.7 Hz, A1 55 Hz), E minor (E1 41.2 Hz), F minor (F1 43.65 Hz) and C minor; avoid keys with the root below 35 Hz (inaudible on laptops). Suggested: D minor / D Dorian for calm, F minor for combat, E phrygian for tension.
- Modes: Aeolian (natural minor) and Dorian for mournful-hopeful, Phrygian (b2) for menace, harmonic minor for stingers (raised 7th over a V chord), Locrian only as a short tension tone.
- Progressions (roman numerals, minor key): i - VI - III - VII (home, warm); i - iv - VI - V (classic dark); i - VII - VI - VII (modal loop, "never resolve" for exploration); i - bII - i - VII (Phrygian menace); i - III - iv - bVII; for combat: i - i - bVI - bVII on a driving pulse. Use 1 chord per 1 to 2 bars. Add 7th/9th/sus2 colours on pads: i9, VImaj7, IIImaj7, VII add9, iv sus4.
- Voice-leading (our judgement): when a chord changes, move each voice by the smallest interval (prefer common tones and steps of 1 to 2 semitones; total movement <= 4 semitones for pads); keep bass on roots; keep the top voice moving stepwise with leaps < a fifth; avoid parallel fifths between bass and top voice in pads.
- Registers: sub 30 to 90 Hz (mono), bass 55 to 250 Hz, pad 130 to 1600 Hz, arp 300 to 3000 Hz, lead 500 to 2000 Hz; stereo width only above 200 Hz.
- Tempo: 62 to 76 bpm for explore (half-time feel with 16th grid), 90 to 120 bpm for combat; tempo changes only at bar boundaries (existing).

### 6.3 Rhythm: Euclidean patterns and humanisation
Euclidean rhythm E(k,n) distributes k onsets as evenly as possible in n steps (Bjorklund's algorithm, structurally the Euclid GCD) [S18]. Catalogue from [S18]: E(3,8) = x . . x . . x . (tresillo); E(5,8) = x . x x . x x . (cinquillo); E(5,12) = x . . x . x . . x . x . (Venda); E(7,12) = x . x x . x . x x . x . (West-African bell); E(4,12) = x . . x . . x . . x . . (fandango clap); E(2,5) = x . x . . ; E(3,4) = x . x x (cumbia); E(2,3) = x . x; E(5,13) = x . . x . x . . x . x . . [S18]. Use: kick E(3..5, 16); closed hats E(7..11,16) with accent on E(3,8) onsets; snare/clap on 2 and 4 (steps 4 and 12) or E(2,16) rotated; arp E(5..9, 16) with note choices from the chord. Rotation (offset 0 to n-1) generates variations; rotate by 1 step every 4 bars.
Humanisation (our judgement): timing jitter +-4 to 12 ms (Gaussian, sigma 5 ms) on hats and arps but zero on kick/bass in tempo-locked beds; velocity variation +-12 %; swing 52 to 58 % on 16ths for calm sections, 50 % for combat; ghost notes 20 to 35 % velocity every 3rd 16th for hats.
Generative choice: markov chain on scale degrees for bass and arps: transitions favour repeated root (40 %), fifth (20 %), octave (10 %), minor third / seventh (30 %); arp contour: up 3 then down 1; restrict range to an octave and a half. Grammar for phrases: Phrase -> A A' B A''; A = 2 bars motif; A' = A with one note changed; B = contrast: different rhythm rotation. Keep melodies to 4 to 6 pitches (pentatonic minor + b2 for tension). Use the same motif on lead for stingers.

### 6.4 Patch design (subtractive/FM, all with the existing osc/filter blocks)
- Pad: 3 PolyBLEP saws detuned +-7 and +-13 cents (supersaw-lite, 5 voices: 0, +-7, +-14 cents), plus a sine one octave below at -6 dB; LP SVF 12 dB cutoff 600 to 1800 Hz, Q 0.7, slow LFO 0.05 to 0.15 Hz (depth +-20 % of cutoff); amplitude attack 600 to 1500 ms, release 1.5 to 3 s; chorus: 2 delay lines 12 and 17 ms modulated at 0.3 and 0.23 Hz (depth 1.5 ms); level -22 LUFS bed; stereo spread by detuning left/right voices differently.
- Sub bass: sine + 2nd harmonic through tanh drive 1.5 (so 100 Hz content exists), mono, attack 8 ms, decay following the bar pattern; sidechain to the kick (pumping): gain duck -9 dB at the kick, release 120 to 180 ms exp.
- Mid bass pulse: saw + square (PWM 30 %), LP cutoff envelope from 2500 to 250 Hz over 120 ms (Q 1.2), 8th-note pulse; slight saturation; this is the "DOOM-style" growl proxy (timbre target only [S31]).
- Arp: pulse wave 25 % + saw, LP 1800 Hz + envelope decay 90 ms, delay (dotted 8th, feedback 0.35, LP 3 kHz), 16th Euclidean pattern.
- Lead/motif: FM pair (carrier sine, modulator sine ratio 2 or 3.5, index 2 to 0.5 decaying over 400 ms) for a bell/metallic tone; vibrato 5 Hz depth 6 cents after 250 ms.
- Drone texture: filtered noise 180 to 900 Hz + two sines a fifth apart, 20 s slow swell, level -32 LUFS.
- Percussion hits can use the SFX synth (impact/metal modal hits at low pitch) for "industrial" feel.

### 6.5 Drum synthesis (analogue models)
- Kick [S21]: harmonic low source (triangle or LP saw; or sine + 2nd partial); amplitude and pitch both from one AR contour, but the pitch moves only about 10 % ("a couple of semitones") while amplitude moves 100 % [S21]; a click from a very short noise burst or a fast-swept LP/HP on the bandpass [S21]; mid-band cluster from two FM-linked oscillators into a band-pass for 250 Hz to 1 kHz [S21]. Concretely (our parameters, structure from S21): body sine 55 Hz start pitch 62 Hz -> 50 Hz with tau_p 25 ms, amplitude tau 220 ms, click: noise 2 ms HP 3 kHz at -12 dB, drive 1.2. For a harder "club" kick start the pitch at 160 Hz and fall to 52 Hz in 18 ms (EXTRA; our judgement).
- Snare [S22]: two tonal shell modes (909 model: 180 Hz and 330 Hz oscillators with separate VCA/envelopes; little pitch decay) plus noise through an LP then split into two paths with different HP, different envelope decays, recombined [S22]. Our: tone 180 Hz tau 60 ms, tone 330 Hz tau 40 ms, noise HP 1.5 kHz tau 110 ms (long path) + noise HP 4 kHz tau 40 ms (snap), mix tones 0.6 / noise 1.0; clap: 3 to 4 noise bursts 10 to 15 ms apart then a tail (our judgement).
- Hats: 6 detuned square waves (metallic ratios, e.g. 205.3, 304.4, 369.6, 522.7, 540, 800 Hz as in 808 analyses: NOT sourced; treat as our recollection) through BP 7 to 10 kHz and HP 6 kHz, closed decay 30 to 60 ms, open 250 to 400 ms; or white noise with BP 8 kHz Q 3.
- Toms: sine with pitch envelope 1.5 octave over 30 ms (tom), amplitude tau 150 to 350 ms.
- Low percussion for "industrial": modal hits (bar ratios [S26]) f1 80 to 200 Hz with T60 0.4 s, LP at 1.5 kHz, reverb send.
- Sidechain pumping: gain duck on pads/bass triggered by the kick, depth -6 to -9 dB, attack 2 ms, release 150 to 250 ms exp, tempo-synced at 1/4.

### 6.6 Mapping intensity to material (concrete)
| I range | layers | tempo feel | harmony |
|---|---|---|---|
| 0 to 0.15 | drone + sparse pad swells; silence allowed | none | root drone, sus2 |
| 0.15 to 0.35 | + sub pulse (whole notes) + soft arp | 64 bpm | i - VII - VI - VII |
| 0.35 to 0.6 | + bass pulse (8ths), + perc low (E(3,8)) | 84 bpm | i - iv - VI - V |
| 0.6 to 0.85 | + hats, snare/clap, lead motif | 104 bpm | i - VI - III - VII |
| 0.85 to 1 | + double-time hats, distorted mid bass, risers | 120 bpm | i - bVI - bVII loop |
Thresholds with hysteresis as in 6.1: on-thresholds 0.15, 0.35, 0.6, 0.85; off = on - 0.14.

## 7. Verification without ears

Nothing below replaces listening; it catches the failures that spectrograms and RMS miss, and it lets engineers iterate
without waiting for the user. All metrics are computable offline from the rendered buffers with the existing analysis.rs
(FFT available in-engine); thresholds are our judgement unless tagged. The ISO-based and BS.1770-based ones are tagged.

### 7.1 Metrics to add to the analysis report
1. Onset sharpness: time from 10 % to 90 % of the peak of the rectified, 0.25 ms-smoothed envelope (rise time, ms) and the peak/early-RMS ratio (peak over RMS of the first 20 ms, dB). Target: gunshot/impact/click rise < 1.0 ms (shot), footstep heel rise 1 to 6 ms, explosion shock rise 0.3 to 3 ms then body rise 20 to 120 ms (far variant rise 20 to 120 ms).
2. Spectral flux per 5 ms frame (positive differences of log-magnitude STFT, 512 window at 48 kHz) and "flux peak at onset / flux median in the tail". Sharp transient sounds have a flux spike at t = 0 > 10 x the tail median; footstep grains show a noisy flux floor; hums show flux near zero (target flux ratio < 0.2 for tone beds).
3. Band energy envelopes against a profile: octave bands 31.5 Hz to 16 kHz (10 bands, via the biquad band-pass), computed in 10 ms frames and compared to a target tilt (table 7.2). Report the band-by-band delta in dB; fail if any band is out of range by > 6 dB for > 20 % of the active duration.
4. Time-sliced spectral centroid (0 to 10 ms, 10 to 50 ms, 50 to 200 ms, tail), not just overall. For a rifle crack the first 10 ms centroid should be 2.5 to 5 kHz even if the global centroid is 800 Hz.
5. Crest factor (peak/RMS) over the active region: gunshots 14 to 20 dB, explosions 10 to 14, ambience 10 to 14, engines/hums 8 to 12. Rubber/prop thumps at 12 to 13 dB already near the low end.
6. Loudness: integrated LUFS per clip via 4.10 (K-weighting, 400 ms blocks, gates) [S14][S13]. Too short clips (< 400 ms) have no valid gating block; use the "sample-peak-aligned short-term" or pad with silence to 400 ms, and also report momentary max. Loudness range (LRA) for the 40 s scenario: report 10th to 95th percentile spread of short-term loudness (EBU Tech 3342, not read); target LRA 8 to 14 LU for combat scenario, 3 to 6 LU for exploration (our judgement).
7. True peak: 4x oversampled peak after the limiter <= -1 dBTP [S13]; inter-sample overs count.
8. Roughness/sharpness (psychoacoustic proxies): sharpness (acum-like) = weighted centroid with Zwicker-style weighting above 16 Bark; as a cheap proxy use the ratio of energy above 3 kHz to total energy in the first 50 ms of a sound intended to be dull (footsteps, impacts) and require < 15 %. Roughness proxy: modulation power in the 30 to 150 Hz band of the 1 to 6 kHz band envelope (peaks there give a rough, buzzy or "ringing" quality); flag clips where this exceeds 20 % of envelope power unless it is a deliberate buzz (drone, electricity).
9. Loop seam tests (all LoopS): (a) magnitude of the sample discontinuity at the seam, compared to the typical sample-to-sample difference in the clip (should be within 2x); (b) spectral difference: STFT magnitude of 100 ms before the seam vs 100 ms after the seam, log spectral distance < 3 dB RMS across 100 Hz to 8 kHz; (c) envelope continuity: |RMS_tail_100ms - RMS_head_100ms| < 0.5 dB; (d) render 3 concatenated cycles (the existing _x3 clips) and verify the autocorrelation peak at lag = loop length is below the bed's periodic expectation (for noise beds, the max normalised autocorrelation at lags > 0.5 s must be < 0.3, else a repeating "pulse" is audible); (e) for tonal loops check phase continuity: the loop must contain integer cycles for each tonal component (existing).
10. Inter-variant distance (variation checks): for each family compute for all variant pairs (i,j): (a) log-spectral distance of 24-band mel/ERB spectra in the first 50 ms (sensitive to identity), (b) time-aligned waveform correlation, (c) envelope RMS difference. Requirement: for "same sound, variation" the identity band distances should be small (LSD < 3 dB) while the grain-level difference is large (waveform correlation < 0.3 at zero lag after aligning onsets); too-similar variants have correlation > 0.8 and LSD < 1 dB (the author's worry). Ensure at least 3 dB LSD in the 2 to 8 kHz band over the tail for tails. Footstep variants: LSD 2 to 5 dB.
11. Spatial tests: ITD from cross-correlation of rendered L/R for a source at 90 degrees: expect 0.6 to 0.7 ms (Woodworth 0.66 ms [S6 formula]); ILD at 4 kHz at 90 degrees: 8 to 15 dB (our target); front/back: spectral difference at 4 to 8 kHz between a source at +30 deg and 150 deg > 2 dB; elevation: notch frequency moves with elevation as in 5.5.
12. Reverb tests: RT60 measured per band by Schroeder backward integration of the impulse response of each zone preset (-5 to -25 dB extrapolated); compare to the preset table of 5.3 within 15 %; echo density (normalised kurtosis / number of non-zero taps per 10 ms) reaches > 0.9 of Gaussian after the mixing time (target 50 to 100 ms; Schlecht-Habets echo-density paper, abstract seen only in search results and not in the index: echo density follows a polynomial in time and the mean delay length sets the mixing time); no spectral peaks > 6 dB over the smoothed 1/3 octave magnitude of the IR (check for ringing/"metallic").
13. Denormal and CPU: sum of the processing cost per block with and without tail silence (should not rise as tails go below -100 dB).
14. Doppler: for a 1 kHz tone passing at 20 m/s check the measured frequency before and after the pass: f_app = f c/(c - v) = 1062 Hz approaching, 944 Hz receding (our arithmetic with c = 343).
15. Distance: for the same sound at 20, 100, 300 m measure level drop (expected 6 dB per doubling minus absorption), centroid decrease and 8 kHz band loss against the ISO values in 3.4 [S12].

### 7.2 Target ranges per sound family (our judgement; calibrate against the first listening session)
| family | length | rise time | crest | first-10 ms centroid | overall centroid | notes |
|---|---|---|---|---|---|---|
| rifle shot (own) | 0.25 to 0.6 s (+ environmental tail) | < 1 ms | 14 to 20 dB | 1.5 to 4 kHz | 500 to 1200 Hz | strong band 80 to 250 Hz in the first 120 ms; tail baked in < 100 ms |
| scattergun | 0.4 to 1.0 s | < 1.5 ms | 11 to 16 | 1 to 3 kHz | 300 to 900 Hz | boom 40 to 160 Hz; centroid 133 Hz is too low |
| launcher | 0.6 to 1.1 s | 1 to 6 ms | 10 to 14 | 0.4 to 1.2 kHz | 200 to 500 Hz | |
| explosion near | 3 to 5 s | shock < 3 ms | 10 to 14 | 1.5 to 4 kHz | 120 to 300 Hz | low band 30 to 120 Hz leads, HF fades by 1.2 s |
| explosion far | 4 to 7 s | 20 to 120 ms | 8 to 12 | < 500 Hz | 80 to 180 Hz | nothing above 3 kHz |
| impact: sand | 0.2 to 0.35 s | 2 to 6 ms | 12 to 18 | 1.5 to 3 kHz (grains) | 300 to 900 Hz | |
| impact: rock/concrete | 0.15 to 0.4 s | < 1 ms | 18 to 24 | 2 to 5 kHz | 500 to 2000 Hz | |
| impact: metal | 0.4 to 1.2 s | < 0.5 ms | 18 to 24 | 2 to 6 kHz | 800 to 2500 Hz | decay of modes measured: T60 0.15 to 0.7 s |
| footstep: sand | 0.15 to 0.3 s | 8 to 30 ms | 10 to 15 | 600 to 2000 Hz | 400 to 1500 Hz | centroid 313 Hz: too thudded |
| footstep: hard | 0.1 to 0.25 s | 1 to 5 ms | 16 to 24 | 1 to 3 kHz | 300 to 1200 Hz | |
| servo/motor loop | 1 to 4 s | n/a | 6 to 10 | n/a | 800 to 2500 Hz | line spectrum, flux ratio < 0.2 |
| drone loop | 4 s+ | n/a | 8 to 13 | n/a | 400 to 1500 Hz | harmonic comb of BPF + 1.5 to 6 kHz AM noise; beating rate 1 to 8 Hz visible in the envelope of the 100 to 400 Hz band |
| wind loop | 24 s | n/a | 10 to 14 | n/a | 250 to 500 Hz | content above 4 kHz < -40 dB re peak except gust-gated hiss; level modulation depth 6 to 12 dB over 8 to 20 s |
| UI | 0.03 to 0.3 s | < 2 ms | 10 to 14 | 1 to 3 kHz | | |
Spectral slope checks (our judgement): pink noise slope -3 +-0.5 dB/oct from 50 Hz to 10 kHz; wind bed -9 to -12 dB/oct above 1 kHz.

### 7.3 Cross-checks against measured facts
- Gunshot timing template [S9]: for a simulated enemy shot at 8.4 m, measure (blast arrival - crack arrival) and check about 15.5 ms (21 - 5.5 ms from the paper) when listener is near the bullet path.
- Muzzle blast duration of the generated transient < 5 ms (energy in first 5 ms > 60 % of the first 50 ms energy for the click+crack group) [S10].
- Explosion distance attenuation vs the ISO table (3.4).
- Modal sounds: measured T60 per mode within 20 % of the table value.

### 7.4 What only a human listen can decide (checklist for the user)
Play each item in the headphones and on laptop speakers; note pass/fail and one adjective.
1. Pulse rifle: does it feel powerful and physical, or like a toy/laser? (check the first 150 ms; is there a "zip" or whistling sweep? is there chest-like weight on laptop speakers?)
2. Gun repetition: fire 20 shots in bursts; do you hear the same sample? is the rhythm pleasant, not machine-gun-like?
3. Scattergun and launcher: is the boom clean (no mud) and distinct from the rifle? Is the launcher "thoomp" hollow and round?
4. Explosion at 10 m, 100 m, 400 m: does the far one sound far (dull, delayed, rumbling) rather than just quiet? Does the near one hurt a little, then decay naturally?
5. Impacts: shoot sand, rock, concrete, metal, wood: can you identify the material without looking? Ricochets: believable whine, not cartoon?
6. Rolling/scraping props: believable, or is the loop obvious? Does a crate sound like wood when it hits concrete?
7. Footsteps on each surface: sand sounds like sand, not like dirt thud; any repetition after 10 steps?
8. Wind: does it read as dry open desert (airy, low, band-limited), or as white noise / a vacuum cleaner? Gusts natural? Any audible loop point or pump every 24 s?
9. Drones: pass-by Doppler natural? Do the four rotors "wobble" without sounding like a siren? Motors: servo feels mechanical, not sci-fi toy?
10. Alerts: scary vs cheesy? Distinct per enemy type?
11. Space: stand in the open, near a cliff, in a hangar: does the tail differ audibly and sensibly? Are echoes off the cliff believable (delay in line with distance)? Zone transitions without clicks or pumping?
12. Elevation: can you tell a drone above from one in front? Front/back distinguishable with eyes closed?
13. Mix: can you hear footsteps and wind in a lull and still understand a gunfight? Does the ambience duck sensibly? Any fatigue after 10 minutes of fire?
14. Music: does the exploration music leave silence? Does the combat music build in a believable way, with no abrupt cuts or pumping? Any layer that clashes in key?
15. Loudness: no clipping or limiter pumping on a close explosion plus rifle fire; headphones comfortable at the normal system volume.

## 8. Gaps (what we could not find or verify)
- Farnell's book prose (Designing Sound) is not freely online; only the official Pd example patches were read (via a page summariser, so constants are as reported by that summary), not the book's explanations of why the models work [S1].
- Brown-Duda equations and Table I did not survive PDF text extraction; ITD, alpha(theta) and pinna delay formulas in 4.9 are recalled from the paper's well-known forms and must be verified against Eq. 2 to 8 and Table I before being treated as exact. Table I's coefficient values (rho, A, B, D for the six pinna events) are therefore NOT given; section 5.5 uses our own single-reflection simplification.
- Dattorro's delay-line lengths inside Fig. 1 (input diffusers, tank delays) were not recoverable from the extracted text (only 672 and 908 as modulated allpass delays and Table 1/2 numbers); read the figure in the PDF if a plate reverb is built.
- ISO 9613-1 itself and ITU-R BS.1770 itself were not read (paywall / 404). The air-absorption formulas came from a secondary page that reproduces the standard (internally consistent and matching known values), and the K-weighting parameters came from an independent implementation: both are good but verify against the standard text before certifying loudness.
- Free circular-plate, shell, bell and barrel mode tables (published mode frequencies) were not found in a primary source: only free-free bar ratios from search snippets [S26]. The existing METAL_RATIOS and PLATE_RATIOS in physical.rs have no verified origin here.
- No measured data on explosion acoustics (blast spectra, positive-phase duration vs charge), nor a primary explosion-sound design source, beyond Farnell's Pd model and our own reasoning.
- Drone noise: only a modulation paper intro [S23] and search snippets (NASA quadcopter harmonics, Gan et al. 2025 multirotor modulation); no source on beating between slightly detuned rotors; the 1 to 8 Hz beating and the BPF numbers are our judgement.
- Mixing: the DICE slide text gave the HDR concept and the 135/95 dB figures but not the mapping curve, release time or thresholds; Clerwall's GDC 2009 deck (404) and Overwatch/DOOM/Halo-music GDC material were not accessible; Valhalla DSP blog (403) and Costello's FDN posts, Schlecht-Habets echo-density paper and JOS FDN absorption/delay-length pages were not read.
- Adaptive music: no primary technical source on intensity hysteresis (DOOM, Left 4 Dead director) or on generative composition beyond Halo's tag structure [S19], Weir's interview [S20] and Toussaint's rhythms [S18]; chord progressions, voice-leading rules, patch recipes and drum parameters in section 6 are our judgement, supported structurally by Reid's drum articles [S21][S22] only.
- minBLEP (Brandt) and musicdsp archive were not read; PolyBLEP 4-point signs must be taken from [S11] Table III directly.
- Variation budgets, per-sound targets, loudness targets and thresholds in 5.8, 7.1 and 7.2 are our judgement; no source quantifies how many variants are enough.
- Nothing in this document was auditioned. All recipes are starting points to be tuned by ear by the user.
