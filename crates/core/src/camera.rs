//! Perspective camera orbiting a center point.
//!
//! Mouse rotation turns the camera (the scene stays put), as in ChimeraX.
//! `rotation` maps world directions to view directions; in view space the
//! camera looks down -Z with +Y up.

use glam::{Mat4, Quat, Vec3};

use crate::structure::Sphere;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub rotation: Quat,
    /// World-space point at the center of the view; rotations pivot here.
    pub center: Vec3,
    pub distance: f32,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    /// Viewport width / height; the app updates it every frame.
    pub aspect: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            rotation: Quat::IDENTITY,
            center: Vec3::ZERO,
            distance: 50.0,
            fov_y: 30f32.to_radians(),
            aspect: 1.0,
        }
    }
}

impl Camera {
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::from_translation(Vec3::new(0.0, 0.0, -self.distance))
            * Mat4::from_quat(self.rotation)
            * Mat4::from_translation(-self.center)
    }

    /// Projection with depth range 0..1 (wgpu convention).
    pub fn projection(&self, near: f32, far: f32) -> Mat4 {
        // wgpu uses the DirectX clip-space convention (y up, depth 0..1).
        glam::camera::rh::proj::directx::perspective(self.fov_y, self.aspect, near, far)
    }

    /// Near/far planes enclosing `scene` with some margin.
    pub fn near_far(&self, scene: Option<Sphere>) -> (f32, f32) {
        let Some(s) = scene else { return (0.1, 1000.0) };
        let d = (self.eye() - s.center).length();
        let far = d + s.radius * 1.1 + 1.0;
        let near = (d - s.radius * 1.1).max(far * 1e-4).max(0.01);
        (near, far)
    }

    pub fn eye(&self) -> Vec3 {
        self.center + self.rotation.inverse() * Vec3::new(0.0, 0.0, self.distance)
    }

    /// World-space direction of the screen's +X axis.
    pub fn right(&self) -> Vec3 {
        self.rotation.inverse() * Vec3::X
    }

    /// World-space direction of the screen's +Y axis.
    pub fn up(&self) -> Vec3 {
        self.rotation.inverse() * Vec3::Y
    }

    /// Rotate the view about an axis given in view coordinates.
    pub fn rotate(&mut self, axis_view: Vec3, angle: f32) {
        if let Some(axis) = axis_view.try_normalize() {
            self.rotation = (Quat::from_axis_angle(axis, angle) * self.rotation).normalize();
        }
    }

    /// The world-space rotation that has the same on-screen effect as
    /// rotating the scene about `axis_view` (used to rotate models
    /// independently while tiled).
    pub fn world_rotation(&self, axis_view: Vec3, angle: f32) -> Quat {
        let Some(axis) = axis_view.try_normalize() else {
            return Quat::IDENTITY;
        };
        // View of p after a camera rotation Q is Q·R·p; the same picture with
        // the old camera needs the world rotation q = R⁻¹·Q·R.
        let world_axis = self.rotation.inverse() * axis;
        Quat::from_axis_angle(world_axis, angle)
    }

    /// Pan by an offset in view units (Å at the center plane).
    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.center -= self.right() * dx + self.up() * dy;
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).max(0.1);
    }

    /// Size of one pixel in Å at the center plane.
    pub fn pixel_size(&self, viewport_height_px: f32) -> f32 {
        2.0 * self.distance * (self.fov_y * 0.5).tan() / viewport_height_px.max(1.0)
    }

    /// Center the sphere and move back until it fits in the view.
    pub fn fit(&mut self, sphere: Sphere) {
        let half_y = self.fov_y * 0.5;
        let half_x = (half_y.tan() * self.aspect).atan();
        let half = half_y.min(half_x);
        self.center = sphere.center;
        self.distance = sphere.radius / half.sin();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_sphere_is_inside_view() {
        let mut cam = Camera {
            aspect: 2.0,
            ..Default::default()
        };
        let s = Sphere {
            center: Vec3::new(10.0, 0.0, 0.0),
            radius: 5.0,
        };
        cam.fit(s);
        let clip = cam.projection(0.1, 100.0) * cam.view_matrix();
        for p in [s.center + cam.up() * 4.9, s.center - cam.right() * 4.9] {
            let c = clip * p.extend(1.0);
            let ndc = c / c.w;
            assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0, "{ndc:?}");
        }
    }

    #[test]
    fn world_rotation_matches_camera_rotation() {
        let mut cam = Camera::default();
        cam.rotate(Vec3::Y, 0.7);
        let q = cam.world_rotation(Vec3::X, 0.3);
        let p = Vec3::new(1.0, 2.0, 3.0);
        // Rotating the point by q and viewing with the old camera equals
        // viewing the original point with the camera rotated by the same drag.
        let mut cam2 = cam;
        cam2.rotate(Vec3::X, 0.3);
        let a = cam.view_matrix().transform_point3(q * p);
        let b = cam2.view_matrix().transform_point3(p);
        assert!((a - b).length() < 1e-4, "{a} vs {b}");
    }
}
