//! Scene selection for the render lab: the synthetic test scene or the real generated level.

use crate::cli::Cli;
use crate::levelscene::LevelScene;
use crate::modes::bench;
use crate::testscene::TestScene;
use crate::views;
use glam::Vec3;
use nocturne_render::{Camera, RenderFrame, Renderer};

pub enum Scene {
    Test(TestScene),
    Level(LevelScene),
}

fn catmull(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

impl Scene {
    pub fn new(r: &mut Renderer, cli: &Cli) -> Self {
        let mut s = if cli.scene_test { Scene::Test(TestScene::new(r)) } else { Scene::Level(LevelScene::new(r, cli.texture_size)) };
        if let Some(t) = cli.time_of_day {
            s.set_time_of_day(t);
        }
        s
    }
    pub fn set_time_of_day(&mut self, t: f32) {
        match self {
            Scene::Test(s) => s.time_of_day = t,
            Scene::Level(s) => s.time_of_day = t,
        }
    }
    pub fn time_of_day(&self) -> f32 {
        match self {
            Scene::Test(s) => s.time_of_day,
            Scene::Level(s) => s.time_of_day,
        }
    }
    pub fn tick(&mut self) {
        match self {
            Scene::Test(s) => s.tick(),
            Scene::Level(s) => s.tick(),
        }
    }
    pub fn frame(&mut self, camera: Camera, alpha: f32, time: f32, dt: f32) -> RenderFrame<'_> {
        match self {
            Scene::Test(s) => s.frame(camera, alpha, time, dt),
            Scene::Level(s) => s.frame(camera, alpha, time, dt),
        }
    }
    pub fn reset_history(&mut self) {
        match self {
            Scene::Test(s) => s.reset_history(),
            Scene::Level(s) => s.reset_history(),
        }
    }
    /// Named view lookup. Unknown names return None.
    pub fn view(&self, name: &str) -> Option<Camera> {
        match self {
            Scene::Test(_) => views::find(name).and_then(|v| v.camera()),
            Scene::Level(s) => {
                // `NOCTURNE_CAM="ex,ey,ez,tx,ty,tz[,fov]"` defines a view named "cam" (ad-hoc close-ups for inspection).
                if name == "cam" {
                    if let Ok(v) = std::env::var("NOCTURNE_CAM") {
                        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        if n.len() >= 6 {
                            return Some(Camera::look_at(Vec3::new(n[0], n[1], n[2]), Vec3::new(n[3], n[4], n[5]), n.get(6).copied().unwrap_or(60.0).to_radians()));
                        }
                    }
                }
                s.views.iter().find(|v| v.name == name).map(|v| Camera::look_at(v.eye, v.target, v.fov_deg.to_radians()))
            }
        }
    }
    pub fn view_names(&self) -> Vec<String> {
        match self {
            Scene::Test(_) => views::VIEWS.iter().map(|v| v.name.to_string()).collect(),
            Scene::Level(s) => s.views.iter().map(|v| v.name.clone()).collect(),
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
            Scene::Level(s) => {
                let r = &s.route;
                let n = r.len();
                let x = u.rem_euclid(1.0) * n as f32;
                let i = x.floor() as usize % n;
                let t = x - x.floor();
                let at = |k: isize| r[(i as isize + k).rem_euclid(n as isize) as usize];
                let eye = catmull(at(-1).0, at(0).0, at(1).0, at(2).0, t);
                let target = catmull(at(-1).1, at(0).1, at(1).1, at(2).1, t);
                Camera::look_at(eye, target, 75f32.to_radians())
            }
        }
    }
}
