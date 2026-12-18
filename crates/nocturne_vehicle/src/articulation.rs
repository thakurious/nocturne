//! Articulated vehicle details: spring-damped doors with latch events, driver enter/exit
//! transitions, multi-turn steering wheel rotation, brake/reverse/turn-signal/hazard lights and
//! interceptor emergency strobes. Purely simulation-side; a presentation layer reads the angles
//! and light state to animate door meshes, lamps and the steering wheel.

use crate::archetypes::VehicleArchetype;
use glam::Vec3;
use std::f32::consts::TAU;

/// Maximum door hinge swing (radians, ~62 degrees).
pub const MAX_DOOR_ANGLE_RAD: f32 = 1.08;

/// Four passenger/driver door slots ordered front-left, front-right, rear-left, rear-right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DoorSlot {
    FrontLeft,
    FrontRight,
    RearLeft,
    RearRight,
}

impl DoorSlot {
    /// All slots in fixed order.
    pub const fn all() -> [DoorSlot; 4] {
        [DoorSlot::FrontLeft, DoorSlot::FrontRight, DoorSlot::RearLeft, DoorSlot::RearRight]
    }

    /// Array index (`FL = 0, FR = 1, RL = 2, RR = 3`).
    pub fn index(self) -> usize {
        match self {
            DoorSlot::FrontLeft => 0,
            DoorSlot::FrontRight => 1,
            DoorSlot::RearLeft => 2,
            DoorSlot::RearRight => 3,
        }
    }
}

/// Latch event emitted when a door finishes swinging fully open or fully shut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorLatchEvent {
    Opened(DoorSlot),
    Closed(DoorSlot),
}

/// Driver occupancy transition state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OccupancyState {
    Empty,
    Entering { progress: f32 },
    DriverSeated,
    Exiting { progress: f32 },
}

/// Vehicle lighting state updated every simulation step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleLightsState {
    pub headlights: bool,
    pub high_beams: bool,
    /// Smoothed brake pedal/lamp intensity in `0..=1`.
    pub brake_intensity: f32,
    /// Reverse gear lamp active (`gear < 0`).
    pub reverse: bool,
    /// Raw turn-signal request flags (`hazard` lights both).
    pub turn_left: bool,
    pub turn_right: bool,
    pub hazard: bool,
    /// Deterministic blink phase in radians (`0..TAU`) while a signal is active.
    pub turn_signal_phase: f32,
    /// True during the illuminated half of the turn-signal/hazard blink cycle.
    pub turn_signal_lit: bool,
    /// Deterministic interceptor emergency strobe phase in radians (`0..TAU`).
    pub emergency_strobe_phase: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransitionKind {
    Enter,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransitionPhase {
    Opening,
    Holding,
    Closing,
}

#[derive(Clone, Copy, Debug)]
struct Transition {
    kind: TransitionKind,
    phase: TransitionPhase,
    progress: f32,
    hold_time: f32,
}

/// Full articulated state for one vehicle.
#[derive(Clone, Debug)]
pub struct VehicleArticulation {
    /// Door hinge pivots in chassis-local coordinates `[FL, FR, RL, RR]`.
    pub door_hinges_local: [Vec3; 4],
    /// Steering wheel hub position in chassis-local coordinates.
    pub steering_wheel_local: Vec3,
    /// Steering column pitch in radians.
    pub steering_column_pitch_rad: f32,
    /// Current smoothed steering wheel angle in radians (~2.5 turns lock-to-lock at 8.5x steer).
    pub steering_wheel_rad: f32,
    /// Current occupancy transition state.
    pub occupancy: OccupancyState,
    /// Current lighting state.
    pub lights: VehicleLightsState,
    door_angle: [f32; 4],
    door_velocity: [f32; 4],
    door_target_open: [bool; 4],
    opened_event_sent: [bool; 4],
    closed_event_sent: [bool; 4],
    transition: Option<Transition>,
}

impl Default for VehicleArticulation {
    fn default() -> Self {
        Self::new(&VehicleArchetype::for_class(crate::archetypes::VehicleClass::LuxurySedan))
    }
}

impl VehicleArticulation {
    /// Create articulation state anchored to an archetype's interior and door hinge layout.
    pub fn new(archetype: &VehicleArchetype) -> Self {
        Self {
            door_hinges_local: archetype.door_hinges_local,
            steering_wheel_local: archetype.steering_wheel_local,
            steering_column_pitch_rad: archetype.steering_column_pitch_rad,
            steering_wheel_rad: 0.0,
            occupancy: OccupancyState::Empty,
            lights: VehicleLightsState::default(),
            door_angle: [0.0; 4],
            door_velocity: [0.0; 4],
            door_target_open: [false; 4],
            opened_event_sent: [false; 4],
            closed_event_sent: [false; 4],
            transition: None,
        }
    }

    /// Current hinge angle for a door slot in radians (`0..=1.08`).
    pub fn door_angle(&self, slot: DoorSlot) -> f32 {
        self.door_angle[slot.index()]
    }

    /// Whether a door slot is currently commanded open.
    pub fn door_target_open(&self, slot: DoorSlot) -> bool {
        self.door_target_open[slot.index()]
    }

    /// Toggle a door's open/closed target.
    pub fn toggle_door(&mut self, slot: DoorSlot) {
        let i = slot.index();
        self.set_door_target(slot, !self.door_target_open[i]);
    }

    /// Command a door slot open or shut. Clearing the target resets the latch announcement flags
    /// for the next cycle.
    pub fn set_door_target(&mut self, slot: DoorSlot, open: bool) {
        let i = slot.index();
        if self.door_target_open[i] != open {
            self.door_target_open[i] = open;
            if open {
                self.closed_event_sent[i] = false;
            }
        }
    }

    /// Begin the driver entry sequence: wake the driver door, seat the driver, then shut the door.
    pub fn begin_enter(&mut self) {
        if matches!(self.occupancy, OccupancyState::DriverSeated | OccupancyState::Entering { .. }) {
            return;
        }
        self.transition = Some(Transition {
            kind: TransitionKind::Enter,
            phase: TransitionPhase::Opening,
            progress: 0.0,
            hold_time: 0.0,
        });
        self.occupancy = OccupancyState::Entering { progress: 0.0 };
        self.set_door_target(DoorSlot::FrontLeft, true);
    }

    /// Begin the driver exit sequence: wake the driver door, step out, then shut the door.
    pub fn begin_exit(&mut self) {
        if !matches!(self.occupancy, OccupancyState::DriverSeated) {
            return;
        }
        self.transition = Some(Transition {
            kind: TransitionKind::Exit,
            phase: TransitionPhase::Opening,
            progress: 0.0,
            hold_time: 0.0,
        });
        self.occupancy = OccupancyState::Exiting { progress: 0.0 };
        self.set_door_target(DoorSlot::FrontLeft, true);
    }

    /// Advance door hinges, occupancy transitions, steering wheel, lights and deterministic blink
    /// phases. Returns latch events produced on this tick.
    pub fn step(
        &mut self,
        dt: f32,
        vehicle_speed_mps: f32,
        brake_input: f32,
        gear: i8,
        front_steer_rad: f32,
        wants_headlights: bool,
        is_emergency: bool,
    ) -> Vec<DoorLatchEvent> {
        let mut events = Vec::new();
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.05) } else { 0.0 };
        if dt <= 0.0 {
            return events;
        }
        let speed = if vehicle_speed_mps.is_finite() { vehicle_speed_mps.abs() } else { 0.0 };

        // Driving above 12 km/h forces every open door shut and cancels driver transitions.
        if speed > 12.0 / 3.6 {
            let mut any_open = false;
            for i in 0..4 {
                if self.door_target_open[i] || self.door_angle[i] > 0.03 {
                    any_open = true;
                }
                self.set_door_target(DoorSlot::all()[i], false);
            }
            if any_open {
                if let Some(t) = self.transition.take() {
                    match t.kind {
                        TransitionKind::Enter => self.occupancy = OccupancyState::DriverSeated,
                        TransitionKind::Exit => self.occupancy = OccupancyState::Empty,
                    }
                }
            } else if let Some(t) = self.transition.take() {
                match t.kind {
                    TransitionKind::Enter => self.occupancy = OccupancyState::DriverSeated,
                    TransitionKind::Exit => self.occupancy = OccupancyState::Empty,
                }
            }
        }

        // Spring-damped door hinges (slightly underdamped for a soft mechanical settle).
        let omega = 9.5f32;
        let zeta = 0.86f32;
        for i in 0..4 {
            let target = if self.door_target_open[i] { MAX_DOOR_ANGLE_RAD } else { 0.0 };
            let x = self.door_angle[i];
            let v = self.door_velocity[i];
            let acc = omega * omega * (target - x) - 2.0 * zeta * omega * v;
            let mut new_v = v + acc * dt;
            let mut new_x = x + new_v * dt;
            if !new_v.is_finite() {
                new_v = 0.0;
            }
            if !new_x.is_finite() {
                new_x = target;
            }
            if new_x < 0.0 {
                new_x = 0.0;
                if new_v < 0.0 {
                    new_v = 0.0;
                }
            } else if new_x > MAX_DOOR_ANGLE_RAD {
                new_x = MAX_DOOR_ANGLE_RAD;
                if new_v > 0.0 {
                    new_v = 0.0;
                }
            }
            self.door_angle[i] = new_x;
            self.door_velocity[i] = new_v;

            let slot = DoorSlot::all()[i];
            if self.door_target_open[i] {
                if !self.opened_event_sent[i] && new_x >= MAX_DOOR_ANGLE_RAD * 0.94 {
                    self.opened_event_sent[i] = true;
                    self.closed_event_sent[i] = false;
                    events.push(DoorLatchEvent::Opened(slot));
                }
            } else if self.opened_event_sent[i]
                && !self.closed_event_sent[i]
                && new_x <= 0.035
            {
                self.closed_event_sent[i] = true;
                self.opened_event_sent[i] = false;
                events.push(DoorLatchEvent::Closed(slot));
            }
        }

        // Driver enter/exit sequence state machine.
        if let Some(mut t) = self.transition {
            let fl = DoorSlot::FrontLeft.index();
            let angle = self.door_angle[fl];
            match t.phase {
                TransitionPhase::Opening => {
                    let frac = (angle / MAX_DOOR_ANGLE_RAD).clamp(0.0, 1.0);
                    t.progress = 0.0 + frac * 0.35;
                    if angle >= MAX_DOOR_ANGLE_RAD * 0.86 {
                        t.phase = TransitionPhase::Holding;
                        t.hold_time = 0.0;
                    }
                }
                TransitionPhase::Holding => {
                    t.hold_time += dt;
                    t.progress = 0.35 + 0.25 * (t.hold_time / 0.18).clamp(0.0, 1.0);
                    if t.hold_time >= 0.18 {
                        self.set_door_target(DoorSlot::FrontLeft, false);
                        t.phase = TransitionPhase::Closing;
                    }
                }
                TransitionPhase::Closing => {
                    let frac = (angle / MAX_DOOR_ANGLE_RAD).clamp(0.0, 1.0);
                    t.progress = 0.60 + 0.40 * (1.0 - frac);
                    if angle <= 0.035 && !self.door_target_open[fl] {
                        t.progress = 1.0;
                        match t.kind {
                            TransitionKind::Enter => self.occupancy = OccupancyState::DriverSeated,
                            TransitionKind::Exit => self.occupancy = OccupancyState::Empty,
                        }
                        self.transition = None;
                    }
                }
            }
            if self.transition.is_some() {
                self.transition = Some(t);
                let p = t.progress.clamp(0.0, 1.0);
                self.occupancy = match t.kind {
                    TransitionKind::Enter => OccupancyState::Entering { progress: p },
                    TransitionKind::Exit => OccupancyState::Exiting { progress: p },
                };
            }
        }

        // Steering wheel multi-turn tracking (~8.5 rad of rim rotation per radian of road wheel).
        let steer = if front_steer_rad.is_finite() {
            front_steer_rad.clamp(-1.2, 1.2)
        } else {
            0.0
        };
        let target_wheel = steer * 8.5;
        let k = 1.0 - (-dt * 11.0).exp();
        self.steering_wheel_rad += (target_wheel - self.steering_wheel_rad) * k;
        if !self.steering_wheel_rad.is_finite() {
            self.steering_wheel_rad = 0.0;
        }

        // Lighting state.
        self.lights.headlights = wants_headlights;
        if !wants_headlights {
            self.lights.high_beams = false;
        }
        let brake = if brake_input.is_finite() { brake_input.clamp(0.0, 1.0) } else { 0.0 };
        let brake_k = 1.0 - (-dt * 16.0).exp();
        self.lights.brake_intensity += (brake - self.lights.brake_intensity) * brake_k;
        self.lights.brake_intensity = self.lights.brake_intensity.clamp(0.0, 1.0);
        self.lights.reverse = gear < 0;

        let signalling = self.lights.turn_left || self.lights.turn_right || self.lights.hazard;
        if signalling {
            self.lights.turn_signal_phase =
                (self.lights.turn_signal_phase + dt * TAU * 1.35).rem_euclid(TAU);
            self.lights.turn_signal_lit = self.lights.turn_signal_phase < std::f32::consts::PI;
        } else {
            self.lights.turn_signal_phase = 0.0;
            self.lights.turn_signal_lit = false;
        }

        if is_emergency {
            self.lights.emergency_strobe_phase =
                (self.lights.emergency_strobe_phase + dt * TAU * 5.5).rem_euclid(TAU);
        } else {
            self.lights.emergency_strobe_phase = 0.0;
        }

        events
    }
}
