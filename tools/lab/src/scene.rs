//! Scene selection for the pure-engine render lab (`test`, `water`, `terrain`).

use crate::cli::Cli;
use crate::modes::bench;
use crate::testscene::TestScene;
use crate::views;
use glam::Vec3;
use nocturne_render::{Camera, RenderFrame, Renderer};

pub enum Scene {
    Test(TestScene),
}

impl Scene {
    pub fn new(r: &mut Renderer, cli: &Cli) -> Self {
        let mut s = Scene::Test(TestScene::new(r));
        if let Some(t) = cli.time_of_day {
            s.set_time_of_day(t);
        }
        s
    }
    pub fn set_time_of_day(&mut self, t: f32) {
        match self {
            Scene::Test(s) => s.time_of_day = t,
        }
    }
    pub fn time_of_day(&self) -> f32 {
        match self {
            Scene::Test(s) => s.time_of_day,
        }
    }
    pub fn tick(&mut self) {
        match self {
            Scene::Test(s) => s.tick(),
        }
    }
    pub fn frame(&mut self, camera: Camera, alpha: f32, time: f32, dt: f32) -> RenderFrame<'_> {
        match self {
            Scene::Test(s) => s.frame(camera, alpha, time, dt),
        }
    }
    pub fn reset_history(&mut self) {
        match self {
            Scene::Test(s) => s.reset_history(),
        }
    }
    /// Named view lookup. Unknown names return None.
    pub fn view(&self, name: &str) -> Option<Camera> {
        if name == "cam" {
            if let Ok(v) = std::env::var("NOCTURNE_CAM") {
                let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if n.len() >= 6 {
                    return Some(Camera::look_at(
                        Vec3::new(n[0], n[1], n[2]),
                        Vec3::new(n[3], n[4], n[5]),
                        n.get(6).copied().unwrap_or(60.0).to_radians(),
                    ));
                }
            }
        }
        match self {
            Scene::Test(_) => views::find(name).and_then(|v| v.camera()),
        }
    }
    pub fn view_names(&self) -> Vec<String> {
        match self {
            Scene::Test(_) => views::VIEWS.iter().map(|v| v.name.to_string()).collect(),
        }
    }
    pub fn start_camera(&self) -> Camera {
        let first = self.view_names().first().cloned().unwrap_or_default();
        self.view(&first).unwrap_or_else(|| Camera::look_at(Vec3::new(0.0, 3.0, 8.0), Vec3::ZERO, 1.2))
    }
    /// Benchmark camera at normalised route parameter `u` in [0,1) (closed loop).
    pub fn route_camera(&self, u: f32) -> Camera {
        match self {
            Scene::Test(_) => bench::route_camera(u),
        }
    }
}
