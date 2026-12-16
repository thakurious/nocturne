//! Unified Environment & Weather Framework (wave 6 W6-4b): pure CPU, deterministic, renderer-agnostic.
//!
//! `EnvironmentController` owns the top (time, calendar, season, climate, weather transition schedule) and bottom
//! (world integration outputs) layers of the environment stack. Every engine subsystem reads one
//! `WorldEnvironmentSnapshot` per tick: the renderer consumes rain/snow/wetness/puddle/snow/fog/cloud/lightning and
//! the seasonal foliage tint, vegetation and cloth consume `wind_world_xz` + `wind_gust_strength`, vehicles consume
//! `vehicle_grip_scale` and audio consumes the rain/wind levels and thunder triggers.
//!
//! The crate deliberately has no dependency on `nocturne_render` (foundation layering rule in check_arch.py):
//! weather presets here are plain data matching the renderer's preset vocabulary.

use glam::Vec2;

/// Seasonal phase driving daylight length, temperature, snowline, and foliage/grass tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    /// Every season in calendar order.
    pub const ALL: [Season; 4] = [Season::Spring, Season::Summer, Season::Autumn, Season::Winter];

    /// Lower-case stable name (`"spring"`, `"summer"`, `"autumn"`, `"winter"`).
    pub fn name(self) -> &'static str {
        match self {
            Season::Spring => "spring",
            Season::Summer => "summer",
            Season::Autumn => "autumn",
            Season::Winter => "winter",
        }
    }

    /// Parse a season name (case-insensitive, accepts `fall` as an alias for autumn).
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "spring" => Some(Season::Spring),
            "summer" => Some(Season::Summer),
            "autumn" | "fall" => Some(Season::Autumn),
            "winter" => Some(Season::Winter),
            _ => None,
        }
    }

    /// Bias added to the astronomical daylight length, hours (summer long, winter short).
    pub fn day_length_bias(self) -> f32 {
        match self {
            Season::Spring => 0.5,
            Season::Summer => 1.5,
            Season::Autumn => -0.5,
            Season::Winter => -1.5,
        }
    }

    /// Seasonal base temperature at sea level, degrees Celsius.
    pub fn base_temperature_c(self) -> f32 {
        match self {
            Season::Spring => 9.0,
            Season::Summer => 21.0,
            Season::Autumn => 8.0,
            Season::Winter => -6.0,
        }
    }

    /// Height above sea level at which precipitation freezes to snow, metres.
    pub fn snowline_altitude_m(self) -> f32 {
        match self {
            Season::Spring => 2200.0,
            Season::Summer => 3400.0,
            Season::Autumn => 2100.0,
            Season::Winter => 900.0,
        }
    }

    /// Multiplicative foliage/grass tint (linear RGB) applied to leaves, impostors and grass.
    /// Spring is a fresh vibrant green, Summer a deep lush green, Autumn rich golden amber/russet and Winter a
    /// frosted, desaturated dormant grey-green. Summer is the neutral identity used by default render captures.
    pub fn foliage_tint(self) -> [f32; 3] {
        match self {
            Season::Spring => [0.76, 1.14, 0.46],
            Season::Summer => [1.0, 1.0, 1.0],
            Season::Autumn => [1.62, 0.70, 0.22],
            Season::Winter => [0.66, 0.72, 0.80],
        }
    }

    /// Approximate daylight length in hours for a day of year and latitude, including this season's bias.
    pub fn daylight_hours(self, day_of_year: f32, latitude_deg: f32) -> f32 {
        let day = day_of_year.rem_euclid(365.0);
        let decl = 23.44f32.to_radians() * (std::f32::consts::TAU * (day - 80.0) / 365.0).sin();
        let lat = latitude_deg.clamp(-66.0, 66.0).to_radians();
        let cos_h = (-lat.tan() * decl.tan()).clamp(-1.0, 1.0);
        let base = 24.0 / std::f32::consts::PI * cos_h.acos();
        (base + self.day_length_bias()).clamp(3.0, 21.0)
    }
}

/// Climate preset controlling weather probabilities, wind baseline, fog tendency and temperature curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClimateProfile {
    Temperate,
    Alpine,
    Arid,
    Coastal,
}

impl ClimateProfile {
    /// Every climate profile.
    pub const ALL: [ClimateProfile; 4] = [ClimateProfile::Temperate, ClimateProfile::Alpine, ClimateProfile::Arid, ClimateProfile::Coastal];

    /// Stable lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            ClimateProfile::Temperate => "temperate",
            ClimateProfile::Alpine => "alpine",
            ClimateProfile::Arid => "arid",
            ClimateProfile::Coastal => "coastal",
        }
    }

    /// Parse a climate profile name.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "temperate" => Some(ClimateProfile::Temperate),
            "alpine" => Some(ClimateProfile::Alpine),
            "arid" => Some(ClimateProfile::Arid),
            "coastal" => Some(ClimateProfile::Coastal),
            _ => None,
        }
    }

    /// Mean temperature offset from the seasonal sea-level baseline, degrees Celsius.
    pub fn temperature_offset_c(self) -> f32 {
        match self {
            ClimateProfile::Temperate => 0.0,
            ClimateProfile::Alpine => -7.0,
            ClimateProfile::Arid => 7.5,
            ClimateProfile::Coastal => 2.0,
        }
    }

    /// Half the diurnal temperature swing, degrees Celsius (arid swings hardest, coastal mildest).
    pub fn diurnal_range_c(self) -> f32 {
        match self {
            ClimateProfile::Temperate => 5.0,
            ClimateProfile::Alpine => 6.5,
            ClimateProfile::Arid => 9.5,
            ClimateProfile::Coastal => 2.8,
        }
    }

    /// Prevailing wind baseline, m/s.
    pub fn wind_baseline_ms(self) -> f32 {
        match self {
            ClimateProfile::Temperate => 3.0,
            ClimateProfile::Alpine => 4.6,
            ClimateProfile::Arid => 3.4,
            ClimateProfile::Coastal => 5.2,
        }
    }

    /// Baseline fog density, 1/m.
    pub fn fog_tendency(self) -> f32 {
        match self {
            ClimateProfile::Temperate => 0.0006,
            ClimateProfile::Alpine => 0.0011,
            ClimateProfile::Arid => 0.00025,
            ClimateProfile::Coastal => 0.0016,
        }
    }

    /// Monthly-ish temperature curve offset (warm in summer, cold in winter), degrees Celsius.
    pub fn seasonal_curve_c(self) -> f32 {
        match self {
            ClimateProfile::Temperate => 0.0,
            ClimateProfile::Alpine => -3.0,
            ClimateProfile::Arid => 4.0,
            ClimateProfile::Coastal => -1.0,
        }
    }

    /// Raw (unnormalised) weather probability weights in [`WeatherPreset::ALL`] order.
    pub fn weather_weights(self) -> [f32; 8] {
        match self {
            ClimateProfile::Temperate => [20.0, 18.0, 18.0, 10.0, 6.0, 12.0, 4.0, 1.0],
            ClimateProfile::Alpine => [16.0, 14.0, 10.0, 8.0, 5.0, 24.0, 14.0, 0.0],
            ClimateProfile::Arid => [42.0, 8.0, 4.0, 2.0, 2.0, 2.0, 0.0, 24.0],
            ClimateProfile::Coastal => [18.0, 20.0, 24.0, 14.0, 6.0, 8.0, 3.0, 2.0],
        }
    }

}

/// Weather preset vocabulary understood by the environment framework.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WeatherPreset {
    Clear,
    Overcast,
    LightRain,
    HeavyRain,
    Thunderstorm,
    LightSnow,
    Blizzard,
    DustStorm,
}

impl WeatherPreset {
    /// Every preset in climate-weight order.
    pub const ALL: [WeatherPreset; 8] = [
        WeatherPreset::Clear,
        WeatherPreset::Overcast,
        WeatherPreset::LightRain,
        WeatherPreset::HeavyRain,
        WeatherPreset::Thunderstorm,
        WeatherPreset::LightSnow,
        WeatherPreset::Blizzard,
        WeatherPreset::DustStorm,
    ];

    /// Stable lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            WeatherPreset::Clear => "clear",
            WeatherPreset::Overcast => "overcast",
            WeatherPreset::LightRain => "light_rain",
            WeatherPreset::HeavyRain => "heavy_rain",
            WeatherPreset::Thunderstorm => "thunderstorm",
            WeatherPreset::LightSnow => "light_snow",
            WeatherPreset::Blizzard => "blizzard",
            WeatherPreset::DustStorm => "dust_storm",
        }
    }

    /// Parse a weather preset name.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "clear" => Some(WeatherPreset::Clear),
            "overcast" => Some(WeatherPreset::Overcast),
            "light_rain" | "lightrain" => Some(WeatherPreset::LightRain),
            "heavy_rain" | "heavyrain" | "rain" => Some(WeatherPreset::HeavyRain),
            "thunderstorm" | "storm" => Some(WeatherPreset::Thunderstorm),
            "light_snow" | "lightsnow" | "snow" => Some(WeatherPreset::LightSnow),
            "blizzard" => Some(WeatherPreset::Blizzard),
            "dust_storm" | "duststorm" => Some(WeatherPreset::DustStorm),
            _ => None,
        }
    }

    fn targets(self) -> WeatherTargets {
        // Steady-state targets (rain, snow, wetness, puddle, snow_cover, fog_boost, cloud, wind_add).
        match self {
            WeatherPreset::Clear => WeatherTargets { rain: 0.0, snow: 0.0, wetness: 0.0, puddle_level: 0.0, snow_cover: 0.0, fog_boost: 0.0, cloud_coverage: 0.35, wind_add: 0.0 },
            WeatherPreset::Overcast => WeatherTargets { rain: 0.0, snow: 0.0, wetness: 0.08, puddle_level: 0.0, snow_cover: 0.0, fog_boost: 0.0006, cloud_coverage: 0.82, wind_add: 0.6 },
            WeatherPreset::LightRain => WeatherTargets { rain: 0.38, snow: 0.0, wetness: 0.62, puddle_level: 0.28, snow_cover: 0.0, fog_boost: 0.0014, cloud_coverage: 0.74, wind_add: 1.0 },
            WeatherPreset::HeavyRain => WeatherTargets { rain: 0.82, snow: 0.0, wetness: 0.92, puddle_level: 0.68, snow_cover: 0.0, fog_boost: 0.0026, cloud_coverage: 0.89, wind_add: 1.9 },
            WeatherPreset::Thunderstorm => WeatherTargets { rain: 1.0, snow: 0.0, wetness: 1.0, puddle_level: 0.92, snow_cover: 0.0, fog_boost: 0.0034, cloud_coverage: 0.96, wind_add: 3.6 },
            WeatherPreset::LightSnow => WeatherTargets { rain: 0.0, snow: 0.42, wetness: 0.0, puddle_level: 0.0, snow_cover: 0.62, fog_boost: 0.0018, cloud_coverage: 0.82, wind_add: 1.1 },
            WeatherPreset::Blizzard => WeatherTargets { rain: 0.0, snow: 1.0, wetness: 0.0, puddle_level: 0.0, snow_cover: 1.0, fog_boost: 0.0050, cloud_coverage: 0.96, wind_add: 5.2 },
            WeatherPreset::DustStorm => WeatherTargets { rain: 0.0, snow: 0.0, wetness: 0.0, puddle_level: 0.0, snow_cover: 0.0, fog_boost: 0.0080, cloud_coverage: 0.55, wind_add: 6.5 },
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct WeatherTargets {
    rain: f32,
    snow: f32,
    wetness: f32,
    puddle_level: f32,
    snow_cover: f32,
    fog_boost: f32,
    cloud_coverage: f32,
    wind_add: f32,
}

#[derive(Clone, Copy, Debug)]
struct WeatherState {
    rain: f32,
    snow: f32,
    wetness: f32,
    puddle_level: f32,
    snow_cover: f32,
    fog_boost: f32,
    cloud_coverage: f32,
    wind_add: f32,
    lightning_flash: f32,
}

impl Default for WeatherState {
    fn default() -> Self {
        let t = WeatherPreset::Clear.targets();
        Self {
            rain: t.rain,
            snow: t.snow,
            wetness: t.wetness,
            puddle_level: t.puddle_level,
            snow_cover: t.snow_cover,
            fog_boost: t.fog_boost,
            cloud_coverage: t.cloud_coverage,
            wind_add: t.wind_add,
            lightning_flash: 0.0,
        }
    }
}

/// One world-integration snapshot every subsystem reads each tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldEnvironmentSnapshot {
    /// Time of day in hours, `0..24`.
    pub time_of_day: f32,
    /// Current season.
    pub season: Season,
    /// Ambient temperature, degrees Celsius.
    pub temperature_c: f32,
    /// Falling rain strength, `0..1`.
    pub rain: f32,
    /// Falling snow strength, `0..1`.
    pub snow: f32,
    /// Surface wetness, `0..1`.
    pub wetness: f32,
    /// Standing puddle fill level, `0..1`.
    pub puddle_level: f32,
    /// Settled snow blanket, `0..1`.
    pub snow_cover: f32,
    /// Fog density in 1/m (climate baseline plus weather boost).
    pub fog_density: f32,
    /// Cloud coverage, `0..1`.
    pub cloud_coverage: f32,
    /// Lightning flash pulse, `0..1`.
    pub lightning_flash: f32,
    /// World-space XZ wind velocity in m/s, including the seasonal/gust envelope.
    pub wind_world_xz: Vec2,
    /// Normalised storm gust envelope strength, `0..1` (feeds grass/tree sway and cloth wind gusts).
    pub wind_gust_strength: f32,
    /// Multiplicative foliage/grass seasonal tint in linear RGB.
    pub foliage_season_tint: [f32; 3],
    /// Vehicle tyre grip scale: `1.0` dry, `0.78` wet rain, `0.58` blizzard snow/ice.
    pub vehicle_grip_scale: f32,
    /// Audio rain loop level, `0..1`.
    pub audio_rain_level: f32,
    /// Audio wind loop level, `0..1`.
    pub audio_wind_level: f32,
    /// Thunder trigger amplitude (`Some(0..1)`) on the tick a lightning stroke strikes, otherwise `None`.
    pub audio_thunder_trigger: Option<f32>,
}

/// Deterministic environment/weather controller: time, calendar, season, climate and smooth weather transitions.
///
/// Pure CPU and renderer-agnostic; advance it once per simulation tick and feed the returned
/// [`WorldEnvironmentSnapshot`] to the renderer, vegetation, cloth, vehicles and audio.
#[derive(Clone, Debug)]
pub struct EnvironmentController {
    /// Time of day, hours in `0..24`.
    pub time_of_day_hours: f32,
    /// Day of year, `0..365`.
    pub day_of_year: f32,
    /// Latitude in degrees (`-90..90`).
    pub latitude_deg: f32,
    /// Hours of simulated time per real second (1.0 = real time).
    pub time_scale: f32,
    /// Active season.
    pub season: Season,
    /// Active climate profile.
    pub climate: ClimateProfile,
    /// Prevailing horizontal wind direction (normalised on use).
    pub wind_direction_xz: Vec2,
    /// Deterministic seed for lightning and gust phases.
    pub seed: u32,
    target_preset: WeatherPreset,
    state: WeatherState,
    elapsed_s: f32,
    lightning_clock: f32,
    thunder_trigger: Option<f32>,
    trigger_token: u64,
}

impl Default for EnvironmentController {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvironmentController {
    /// Create a controller at noon in summer, temperate climate, clear weather.
    pub fn new() -> Self {
        Self {
            time_of_day_hours: 12.0,
            day_of_year: 172.0,
            latitude_deg: 45.0,
            time_scale: 1.0,
            season: Season::Summer,
            climate: ClimateProfile::Temperate,
            wind_direction_xz: Vec2::new(0.86, 0.5).normalize(),
            seed: 0x51EE_D001,
            target_preset: WeatherPreset::Clear,
            state: WeatherState::default(),
            elapsed_s: 0.0,
            lightning_clock: 0.0,
            thunder_trigger: None,
            trigger_token: 0,
        }
    }

    /// Builder: set the starting time of day.
    pub fn with_time_of_day(mut self, hours: f32) -> Self {
        self.set_time_of_day(hours);
        self
    }

    /// Builder: set the starting day of year.
    pub fn with_day_of_year(mut self, day: f32) -> Self {
        self.day_of_year = if day.is_finite() { day.rem_euclid(365.0) } else { 0.0 };
        self
    }

    /// Builder: set latitude.
    pub fn with_latitude(mut self, latitude_deg: f32) -> Self {
        self.latitude_deg = if latitude_deg.is_finite() { latitude_deg.clamp(-90.0, 90.0) } else { 45.0 };
        self
    }

    /// Builder: set simulated time rate.
    pub fn with_time_scale(mut self, time_scale: f32) -> Self {
        self.time_scale = if time_scale.is_finite() { time_scale.max(0.0) } else { 1.0 };
        self
    }

    /// Builder: set season.
    pub fn with_season(mut self, season: Season) -> Self {
        self.season = season;
        self
    }

    /// Builder: set climate profile.
    pub fn with_climate(mut self, climate: ClimateProfile) -> Self {
        self.climate = climate;
        self
    }

    /// Builder: set deterministic seed.
    pub fn with_seed(mut self, seed: u32) -> Self {
        self.seed = seed;
        self
    }

    /// Set time of day, wrapped into `0..24`.
    pub fn set_time_of_day(&mut self, hours: f32) {
        self.time_of_day_hours = if hours.is_finite() { hours.rem_euclid(24.0) } else { 12.0 };
    }

    /// Set season.
    pub fn set_season(&mut self, season: Season) {
        self.season = season;
    }

    /// Set climate profile.
    pub fn set_climate(&mut self, climate: ClimateProfile) {
        self.climate = climate;
    }

    /// Begin a smooth transition towards `preset` (advance integrates the wetness/puddle/snow lags).
    pub fn set_weather(&mut self, preset: WeatherPreset) {
        self.target_preset = preset;
    }

    /// Jump straight to `preset`'s steady-state targets (for deterministic captures/teleports).
    pub fn set_weather_instant(&mut self, preset: WeatherPreset) {
        self.target_preset = preset;
        let t = preset.targets();
        self.state = WeatherState {
            rain: t.rain,
            snow: t.snow,
            wetness: t.wetness,
            puddle_level: t.puddle_level,
            snow_cover: t.snow_cover,
            fog_boost: t.fog_boost,
            cloud_coverage: t.cloud_coverage,
            wind_add: t.wind_add,
            lightning_flash: 0.0,
        };
        self.lightning_clock = 0.0;
        self.thunder_trigger = None;
    }

    /// The weather preset being transitioned toward.
    pub fn target_preset(&self) -> WeatherPreset {
        self.target_preset
    }

    /// Normalised weather probability weights for the active climate, in [`WeatherPreset::ALL`] order.
    pub fn weather_weights(&self) -> [f32; 8] {
        let raw = self.climate.weather_weights();
        let sum: f32 = raw.iter().sum();
        let inv = if sum > 0.0 { 1.0 / sum } else { 0.0 };
        let mut out = [0.0f32; 8];
        for (o, r) in out.iter_mut().zip(raw) {
            *o = r * inv;
        }
        out
    }

    /// Deterministic weighted preset choice from a unit roll in `[0, 1)`.
    pub fn sample_weather_preset(&self, roll: f32) -> WeatherPreset {
        let weights = self.weather_weights();
        let mut acc = 0.0;
        let r = if roll.is_finite() { roll.rem_euclid(1.0) } else { 0.0 };
        let mut last_nonzero = WeatherPreset::ALL[0];
        for (i, w) in weights.iter().enumerate() {
            if *w > 0.0 {
                last_nonzero = WeatherPreset::ALL[i];
            }
            acc += *w;
            if r < acc {
                return WeatherPreset::ALL[i];
            }
        }
        last_nonzero
    }

    /// Deterministic lightning schedule clock (seconds).
    pub fn lightning_clock(&self) -> f32 {
        self.lightning_clock
    }

    /// Monotonic counter incremented each time a new thunder trigger fires; lets a game detect triggers even if it
    /// polls the snapshot between advances.
    pub fn thunder_trigger_token(&self) -> u64 {
        self.trigger_token
    }

    /// Advance time, calendar and weather state by `dt` seconds and return the integration snapshot.
    pub fn advance(&mut self, dt: f32) -> WorldEnvironmentSnapshot {
        let dt = if dt.is_finite() && dt > 0.0 { dt.min(1.0) } else { 0.0 };
        self.thunder_trigger = None;
        if dt > 0.0 {
            self.elapsed_s += dt;
            let hours = dt * self.time_scale.max(0.0) / 3600.0;
            let total = self.time_of_day_hours + hours;
            if total >= 24.0 {
                self.day_of_year = (self.day_of_year + (total / 24.0).floor()).rem_euclid(365.0);
            }
            self.time_of_day_hours = total.rem_euclid(24.0);

            let t = self.target_preset.targets();
            // Precipitation responds quickly; wind/fog/cloud coverage ease over ~3 s.
            self.state.rain = approach_exp(self.state.rain, t.rain, 2.0, dt);
            self.state.snow = approach_exp(self.state.snow, t.snow, 2.0, dt);
            self.state.wind_add = approach_exp(self.state.wind_add, t.wind_add, 3.0, dt);
            self.state.fog_boost = approach_exp(self.state.fog_boost, t.fog_boost, 3.0, dt);
            self.state.cloud_coverage = approach_exp(self.state.cloud_coverage, t.cloud_coverage, 3.0, dt);

            // Wetness: rain wets in ~15 s, surfaces dry in ~45 s.
            if t.wetness > self.state.wetness {
                self.state.wetness = (self.state.wetness + dt / 15.0 * (0.35 + 0.65 * self.state.rain)).min(t.wetness);
            } else if t.wetness < self.state.wetness {
                self.state.wetness = (self.state.wetness - dt / 45.0 * (1.0 - 0.55 * self.state.rain)).max(t.wetness);
            }
            self.state.wetness = self.state.wetness.clamp(0.0, 1.0);

            // Puddles lag precipitation: fill over ~12 s, drain slowly (~65 s) once wetness recedes.
            if t.puddle_level > self.state.puddle_level {
                let fill = dt / 12.0 * (0.25 + 0.75 * self.state.rain.max(self.state.wetness * 0.5));
                self.state.puddle_level = (self.state.puddle_level + fill).min(t.puddle_level);
            } else if t.puddle_level < self.state.puddle_level {
                let dry = (1.0 - self.state.wetness).clamp(0.05, 1.0);
                let drain = dt / 65.0 * (0.2 + 0.8 * dry);
                self.state.puddle_level = (self.state.puddle_level - drain).max(t.puddle_level);
            }
            self.state.puddle_level = self.state.puddle_level.clamp(0.0, 1.0);

            // Snow accumulation (~30 s) and melt (~40 s, faster when wet).
            if t.snow_cover > self.state.snow_cover {
                let rate = dt / 30.0 * (0.55 + 0.45 * self.state.snow);
                self.state.snow_cover = (self.state.snow_cover + rate).min(t.snow_cover);
            } else if t.snow_cover < self.state.snow_cover {
                let melt_warmth = 0.55 + 0.45 * self.state.wetness;
                self.state.snow_cover = (self.state.snow_cover - dt / 40.0 * melt_warmth).max(t.snow_cover);
            }
            self.state.snow_cover = self.state.snow_cover.clamp(0.0, 1.0);

            // Lightning schedule only runs during thunderstorm targets.
            let storm = self.target_preset == WeatherPreset::Thunderstorm;
            if storm {
                let prev_clock = self.lightning_clock;
                self.lightning_clock += dt;
                let prev_pulse = lightning_pulse(prev_clock, self.seed);
                let pulse = lightning_pulse(self.lightning_clock, self.seed);
                if pulse > 0.25 && prev_pulse <= 0.25 {
                    self.thunder_trigger = Some(pulse);
                    self.trigger_token = self.trigger_token.wrapping_add(1);
                }
                self.state.lightning_flash = pulse;
            } else {
                self.lightning_clock = 0.0;
                self.state.lightning_flash *= (-dt / 0.085).exp();
                if self.state.lightning_flash < 1e-4 {
                    self.state.lightning_flash = 0.0;
                }
            }
        }
        self.snapshot()
    }

    /// Current derived state without advancing the simulation.
    pub fn snapshot(&self) -> WorldEnvironmentSnapshot {
        let s = self.state;
        let day = self.day_of_year.rem_euclid(365.0);
        let time = self.time_of_day_hours.rem_euclid(24.0);
        let seasonal_wave = (std::f32::consts::TAU * (day - 200.0) / 365.0).cos();
        let lat_cool = -(self.latitude_deg.abs() - 45.0) * 0.06;
        let diurnal = self.climate.diurnal_range_c()
            * (std::f32::consts::TAU * (time - 15.0) / 24.0).cos();
        let temperature_c = self.season.base_temperature_c()
            + self.climate.temperature_offset_c()
            + self.climate.seasonal_curve_c() * seasonal_wave
            + lat_cool
            + diurnal
            - 2.5 * s.rain
            - 4.0 * s.snow
            - 1.5 * (s.cloud_coverage - 0.35).max(0.0);

        let gust_raw = gust_envelope(self.elapsed_s, self.seed);
        let storminess = (s.wind_add / 4.0).clamp(0.0, 1.0);
        let wind_gust_strength = (gust_raw * storminess).clamp(0.0, 1.0);
        let dir = if self.wind_direction_xz.length_squared() > 1e-6 {
            self.wind_direction_xz.normalize()
        } else {
            Vec2::new(0.86, 0.5).normalize()
        };
        let wind_speed = (self.climate.wind_baseline_ms() + s.wind_add) * (1.0 + 0.55 * gust_raw * storminess);
        let wind_world_xz = dir * wind_speed;
        let wind_cross = Vec2::new(-dir.y, dir.x);
        let wind_world_xz = wind_world_xz + wind_cross * (0.12 * gust_raw * storminess * wind_speed);

        let snow_influence = (s.snow_cover.max(s.snow * 0.7)).clamp(0.0, 1.0);
        let wet_influence = (s.wetness / 0.92).clamp(0.0, 1.0);
        let grip = 1.0 - 0.22 * wet_influence * (1.0 - snow_influence) - 0.42 * snow_influence;

        WorldEnvironmentSnapshot {
            time_of_day: time,
            season: self.season,
            temperature_c,
            rain: s.rain.clamp(0.0, 1.0),
            snow: s.snow.clamp(0.0, 1.0),
            wetness: s.wetness.clamp(0.0, 1.0),
            puddle_level: s.puddle_level.clamp(0.0, 1.0),
            snow_cover: s.snow_cover.clamp(0.0, 1.0),
            fog_density: (self.climate.fog_tendency() + s.fog_boost).clamp(0.0, 0.02),
            cloud_coverage: s.cloud_coverage.clamp(0.0, 1.0),
            lightning_flash: s.lightning_flash.clamp(0.0, 1.0),
            wind_world_xz,
            wind_gust_strength,
            foliage_season_tint: self.season.foliage_tint(),
            vehicle_grip_scale: grip.clamp(0.5, 1.0),
            audio_rain_level: (s.rain * 0.85 + s.wetness * 0.15 * s.rain).clamp(0.0, 1.0),
            audio_wind_level: ((wind_speed + 3.0 * wind_gust_strength) / 16.0).clamp(0.0, 1.0),
            audio_thunder_trigger: self.thunder_trigger,
        }
    }
}

fn approach_exp(cur: f32, target: f32, tau: f32, dt: f32) -> f32 {
    if tau <= 0.0 {
        return target;
    }
    let k = 1.0 - (-dt / tau).exp();
    cur + (target - cur) * k
}

fn hash01(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / 16_777_216.0
}

/// Deterministic periodic sweeping storm-gust envelope in `0..1`.
fn gust_envelope(t: f32, seed: u32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let p0 = hash01(seed, 0x1234_5678) * std::f32::consts::TAU;
    let p1 = hash01(seed, 0x9ABC_DEF1) * std::f32::consts::TAU;
    let swell = 0.45 + 0.25 * (t * 0.71 + p0).sin() + 0.18 * (t * 1.63 + p1).sin();
    let sweep = (0.5 + 0.5 * (t * 0.43 + p0 * 0.7).sin()).powi(4);
    let flutter = 0.08 * (t * 3.7 + p1 * 1.9).sin();
    (swell * 0.55 + sweep * 0.55 + flutter).clamp(0.0, 1.0)
}

/// Deterministic double-stroke lightning pulse schedule (leader + decaying afterglow).
fn lightning_pulse(clock: f32, seed: u32) -> f32 {
    if !clock.is_finite() || clock < 0.0 {
        return 0.0;
    }
    let period = 5.2f32;
    let slot = (clock / period).floor() as i64;
    let mut best = 0.0f32;
    for d in 0..=1i64 {
        let k = slot - d;
        if k < 0 {
            continue;
        }
        let ku = k as u32;
        let h0 = hash01(ku, seed ^ 0xA511_E9B3);
        let h1 = hash01(ku, seed ^ 0x3C6E_F372);
        let start = k as f32 * period + 0.25 + h0 * 1.6;
        let amp = 0.62 + 0.38 * h1;
        let t = clock - start;
        if t < 0.0 || t > 1.2 {
            continue;
        }
        let main = (-t / 0.075).exp();
        let t2 = t - 0.085 - 0.03 * h1;
        let sub = if t2 > 0.0 { 0.55 * (-t2 / 0.11).exp() } else { 0.0 };
        let fade_tail = 1.0 - smoothstep(0.65, 1.2, t);
        let v = amp * (main + sub).min(1.25) * fade_tail;
        best = best.max(v);
    }
    best.clamp(0.0, 1.0)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if (b - a).abs() < 1e-6 {
        return if x >= b { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seasons_have_distinct_tints_daylight_and_temperature() {
        let tints: Vec<[f32; 3]> = Season::ALL.iter().map(|s| s.foliage_tint()).collect();
        for i in 0..tints.len() {
            assert!(tints[i].iter().all(|c| c.is_finite() && *c > 0.0));
            for j in (i + 1)..tints.len() {
                assert_ne!(tints[i], tints[j], "season tints must be distinct");
            }
        }
        let autumn = Season::Autumn.foliage_tint();
        assert!(autumn[0] > autumn[1] * 1.5 && autumn[0] > autumn[2] * 3.0, "autumn must be golden amber");
        let summer = Season::Summer.foliage_tint();
        assert_eq!(summer, [1.0, 1.0, 1.0], "summer tint is the neutral default");
        let winter = Season::Winter.foliage_tint();
        assert!(winter[0] < winter[1] && winter[1] < winter[2], "winter foliage is cool frosted grey");
        assert!(Season::Summer.base_temperature_c() > Season::Autumn.base_temperature_c());
        assert!(Season::Winter.base_temperature_c() < 0.0);
        assert!(Season::Summer.snowline_altitude_m() > Season::Winter.snowline_altitude_m());
        assert!(Season::Summer.daylight_hours(172.0, 45.0) > Season::Winter.daylight_hours(355.0, 45.0));
        assert_eq!(Season::parse("Fall"), Some(Season::Autumn));
        assert!(Season::parse("monsoon").is_none());
    }

    #[test]
    fn climates_have_valid_probability_weights_and_realistic_baselines() {
        for c in ClimateProfile::ALL {
            let ctl = EnvironmentController::new().with_climate(c);
            let w = ctl.weather_weights();
            let sum: f32 = w.iter().sum();
            assert!((sum - 1.0).abs() < 1e-4, "{} weights sum {sum}", c.name());
            assert!(w.iter().all(|x| *x >= 0.0 && x.is_finite()));
            assert_eq!(ctl.sample_weather_preset(0.0), WeatherPreset::ALL[0]);
            let last = WeatherPreset::ALL.iter().rev().find(|p| w[**p as usize] > 0.0).copied().unwrap();
            assert_eq!(ctl.sample_weather_preset(1.0 - 1e-6), last);
            assert!(c.wind_baseline_ms() > 0.0 && c.fog_tendency() > 0.0);
        }
        let arid = EnvironmentController::new().with_climate(ClimateProfile::Arid);
        let alpine = EnvironmentController::new().with_climate(ClimateProfile::Alpine);
        let w_arid = arid.weather_weights();
        let w_alpine = alpine.weather_weights();
        assert!(w_arid[WeatherPreset::Clear as usize] > w_alpine[WeatherPreset::Clear as usize]);
        assert!(w_arid[WeatherPreset::DustStorm as usize] > 0.1);
        assert!(w_alpine[WeatherPreset::LightSnow as usize] + w_alpine[WeatherPreset::Blizzard as usize] > 0.3);
        assert_eq!(ClimateProfile::parse("Alpine"), Some(ClimateProfile::Alpine));
    }

    #[test]
    fn rain_wets_faster_than_it_dries_and_puddles_lag() {
        let mut ctl = EnvironmentController::new().with_time_of_day(13.0);
        ctl.set_weather(WeatherPreset::HeavyRain);
        for _ in 0..60 {
            ctl.advance(1.0 / 60.0);
        }
        let snap1 = ctl.snapshot();
        assert!(snap1.wetness > 0.02 && snap1.wetness < 0.2, "1s wetness {}", snap1.wetness);
        // Advance 15 more seconds in small steps.
        for _ in 0..15 * 60 {
            ctl.advance(1.0 / 60.0);
        }
        let wet = ctl.snapshot();
        assert!(wet.wetness > 0.85, "15s wetness {}", wet.wetness);
        assert!(wet.rain > 0.7, "15s rain {}", wet.rain);
        assert!(wet.puddle_level > 0.2, "puddles fill lagging rain: {}", wet.puddle_level);
        assert!(wet.puddle_level < wet.wetness, "puddles lag wetness");

        ctl.set_weather(WeatherPreset::Clear);
        for _ in 0..10 * 60 {
            ctl.advance(1.0 / 60.0);
        }
        let mid = ctl.snapshot();
        assert!(mid.wetness < wet.wetness - 0.08, "wetness dry rate too slow: {} -> {}", wet.wetness, mid.wetness);
        assert!(mid.puddle_level > 0.05, "puddles must drain gradually: {}", mid.puddle_level);
        for _ in 0..80 * 60 {
            ctl.advance(1.0 / 60.0);
        }
        let dry = ctl.snapshot();
        assert!(dry.wetness < 0.05, "wetness should dry: {}", dry.wetness);
        assert!(dry.puddle_level < 0.15, "puddles should drain: {}", dry.puddle_level);
        assert!(dry.rain < 0.01);
    }

    #[test]
    fn snow_accumulates_and_melts_and_drives_grip_scale() {
        let mut ctl = EnvironmentController::new().with_season(Season::Winter);
        let dry_grip = ctl.snapshot().vehicle_grip_scale;
        assert!((dry_grip - 1.0).abs() < 1e-4);

        ctl.set_weather(WeatherPreset::Thunderstorm);
        ctl.set_weather_instant(WeatherPreset::HeavyRain);
        let rain_grip = ctl.snapshot().vehicle_grip_scale;
        assert!((rain_grip - 0.78).abs() < 0.015, "wet rain grip {rain_grip}");

        ctl.set_weather_instant(WeatherPreset::Blizzard);
        let blizzard = ctl.snapshot();
        assert!((blizzard.vehicle_grip_scale - 0.58).abs() < 0.01, "blizzard grip {}", blizzard.vehicle_grip_scale);
        assert!(blizzard.snow_cover > 0.95 && blizzard.snow > 0.95);

        let mut fresh = EnvironmentController::new().with_season(Season::Winter);
        fresh.set_weather(WeatherPreset::Blizzard);
        for _ in 0..30 * 60 {
            fresh.advance(1.0 / 60.0);
        }
        assert!(fresh.snapshot().snow_cover > 0.8, "30s snow cover {}", fresh.snapshot().snow_cover);
        fresh.set_weather(WeatherPreset::Clear);
        for _ in 0..80 * 60 {
            fresh.advance(1.0 / 60.0);
        }
        assert!(fresh.snapshot().snow_cover < 0.25, "melted snow {}", fresh.snapshot().snow_cover);
    }

    #[test]
    fn storm_gust_envelope_and_wind_outputs_stay_bounded() {
        let mut clear = EnvironmentController::new().with_seed(7);
        let c0 = clear.advance(1.0 / 60.0);
        assert!(c0.wind_gust_strength.abs() < 1e-4, "clear weather has no storm gust");
        assert!(c0.wind_world_xz.length() > 1.0);

        let mut storm = EnvironmentController::new().with_seed(7);
        storm.set_weather(WeatherPreset::Thunderstorm);
        storm.set_weather_instant(WeatherPreset::Thunderstorm);
        let mut min_g = 1.0f32;
        let mut max_g = 0.0f32;
        let mut last_wind: Option<Vec2> = None;
        for i in 0..12 * 60 {
            let s = storm.advance(1.0 / 60.0);
            assert!(s.wind_gust_strength >= 0.0 && s.wind_gust_strength <= 1.0);
            assert!(s.wind_world_xz.is_finite() && s.audio_wind_level >= 0.0 && s.audio_wind_level <= 1.0);
            min_g = min_g.min(s.wind_gust_strength);
            max_g = max_g.max(s.wind_gust_strength);
            if i % 90 == 0 {
                if let Some(w) = last_wind {
                    assert!((s.wind_world_xz - w).length() > 1e-4, "gust envelope must sweep over time");
                }
                last_wind = Some(s.wind_world_xz);
            }
        }
        assert!(max_g > 0.6, "storm gust must peak: {max_g}");
        assert!(min_g < max_g - 0.2, "storm gust must sweep: {min_g}..{max_g}");
    }

    #[test]
    fn thunderstorm_lightning_is_deterministic_and_triggers_audio() {
        let mut a = EnvironmentController::new().with_seed(0xC0FF_EE01);
        let mut b = EnvironmentController::new().with_seed(0xC0FF_EE01);
        a.set_weather(WeatherPreset::Thunderstorm);
        b.set_weather(WeatherPreset::Thunderstorm);
        a.set_weather_instant(WeatherPreset::Thunderstorm);
        b.set_weather_instant(WeatherPreset::Thunderstorm);
        let mut peak = 0.0f32;
        let mut triggers = 0u32;
        let mut token = a.thunder_trigger_token();
        for _ in 0..20 * 120 {
            let sa = a.advance(1.0 / 120.0);
            let sb = b.advance(1.0 / 120.0);
            assert_eq!(sa, sb, "environment advance must be deterministic");
            peak = peak.max(sa.lightning_flash);
            if sa.audio_thunder_trigger.is_some() {
                triggers += 1;
                assert!(*sa.audio_thunder_trigger.as_ref().unwrap() > 0.25);
            }
            if a.thunder_trigger_token() != token {
                token = a.thunder_trigger_token();
            }
            assert!(sa.rain >= 0.0 && sa.rain <= 1.0 && sa.wetness <= 1.0);
        }
        assert!(peak > 0.5, "no storm lightning pulse: {peak}");
        assert!(triggers >= 2, "expected periodic thunder triggers in 20 s, got {triggers}");
        let mut clear = EnvironmentController::new();
        for _ in 0..5 * 120 {
            let s = clear.advance(1.0 / 120.0);
            assert_eq!(s.lightning_flash, 0.0);
            assert!(s.audio_thunder_trigger.is_none());
        }
        assert_eq!(a.snapshot().foliage_season_tint, a.season.foliage_tint());
    }

    #[test]
    fn time_calendar_temperature_and_determinism_across_climates() {
        let mut c = EnvironmentController::new().with_time_of_day(23.0).with_time_scale(3600.0);
        let s = c.advance(1.0);
        assert!((s.time_of_day - 0.0).abs() < 1e-3, "1h at time_scale 3600 from 23:00 wraps to midnight: {}", s.time_of_day);
        assert!((c.day_of_year - 173.0).abs() < 1e-3, "day of year advances across midnight: {}", c.day_of_year);
        let mut noon = EnvironmentController::new().with_time_of_day(15.0);
        let mut night = noon.clone().with_time_of_day(3.0);
        let t_noon = noon.advance(0.0).temperature_c;
        let t_night = night.advance(0.0).temperature_c;
        assert!(t_noon > t_night + 3.0, "afternoon warmer than pre-dawn: {t_noon} vs {t_night}");
        let arid = EnvironmentController::new().with_climate(ClimateProfile::Arid).snapshot();
        let alpine = EnvironmentController::new().with_climate(ClimateProfile::Alpine).snapshot();
        assert!(arid.temperature_c > alpine.temperature_c + 8.0);
        // Same seed / inputs produce bit-identical snapshots.
        let mut d1 = EnvironmentController::new().with_seed(42);
        let mut d2 = EnvironmentController::new().with_seed(42);
        d1.set_weather(WeatherPreset::LightRain);
        d2.set_weather(WeatherPreset::LightRain);
        for _ in 0..200 {
            assert_eq!(d1.advance(1.0 / 60.0), d2.advance(1.0 / 60.0));
        }
    }
}
