//! Least-squares superposition (Kabsch) and ChimeraX-style iterative pruning.

use flexview_core::glam::{Affine3A, Mat3A, Vec3, Vec3A};
use nalgebra::{Matrix3, Vector3};

/// Rigid transform taking `mobile` onto `fixed` with minimal RMSD, and that
/// RMSD. Computed in f64. Returns `None` for fewer than 3 points or
/// mismatched lengths.
pub fn superpose(mobile: &[Vec3], fixed: &[Vec3]) -> Option<(Affine3A, f32)> {
    let n = mobile.len();
    if n < 3 || n != fixed.len() {
        return None;
    }
    let v = |p: &Vec3| Vector3::new(p.x as f64, p.y as f64, p.z as f64);
    let cm = mobile.iter().map(v).sum::<Vector3<f64>>() / n as f64;
    let cf = fixed.iter().map(v).sum::<Vector3<f64>>() / n as f64;
    let mut h = Matrix3::<f64>::zeros();
    for (m, f) in mobile.iter().zip(fixed) {
        h += (v(m) - cm) * (v(f) - cf).transpose();
    }
    let svd = h.svd(true, true);
    let (u, vt) = (svd.u?, svd.v_t?);
    let d = (vt.transpose() * u.transpose()).determinant().signum();
    let r = vt.transpose() * Matrix3::from_diagonal(&Vector3::new(1.0, 1.0, d)) * u.transpose();
    let t = cf - r * cm;

    let col = |c: usize| Vec3A::new(r[(0, c)] as f32, r[(1, c)] as f32, r[(2, c)] as f32);
    let transform = Affine3A::from_mat3_translation(
        Mat3A::from_cols(col(0), col(1), col(2)).into(),
        Vec3::new(t.x as f32, t.y as f32, t.z as f32),
    );
    Some((transform, rmsd(&transform, mobile, fixed)))
}

pub fn rmsd(transform: &Affine3A, mobile: &[Vec3], fixed: &[Vec3]) -> f32 {
    let sum: f64 = mobile
        .iter()
        .zip(fixed)
        .map(|(m, f)| transform.transform_point3(*m).distance_squared(*f) as f64)
        .sum();
    (sum / mobile.len().max(1) as f64).sqrt() as f32
}

#[derive(Clone, Debug)]
pub struct Pruned {
    pub transform: Affine3A,
    /// RMSD over the surviving pairs.
    pub rmsd: f32,
    /// Indices into the input of the pairs that survived pruning.
    pub kept: Vec<usize>,
    /// RMSD over all input pairs with the final transform.
    pub full_rmsd: f32,
}

/// Superpose, then repeatedly drop far pairs until every remaining pair is
/// within `cutoff` Å. Each round keeps the closest
/// `max(90% of pairs, (pairs within cutoff + all pairs) / 2)`, which is the
/// ChimeraX `align`/`matchmaker` rule. `None` if fewer than 3 pairs remain.
pub fn superpose_pruned(mobile: &[Vec3], fixed: &[Vec3], cutoff: f32) -> Option<Pruned> {
    let mut kept: Vec<usize> = (0..mobile.len()).collect();
    loop {
        let m: Vec<Vec3> = kept.iter().map(|&i| mobile[i]).collect();
        let f: Vec<Vec3> = kept.iter().map(|&i| fixed[i]).collect();
        let (transform, rmsd) = superpose(&m, &f)?;
        let mut d2: Vec<(f32, usize)> = kept
            .iter()
            .map(|&i| {
                (
                    transform
                        .transform_point3(mobile[i])
                        .distance_squared(fixed[i]),
                    i,
                )
            })
            .collect();
        d2.sort_by(|a, b| a.0.total_cmp(&b.0));
        let cutoff2 = cutoff * cutoff;
        if d2.last().is_none_or(|x| x.0 <= cutoff2) {
            return Some(Pruned {
                transform,
                rmsd,
                kept,
                full_rmsd: self::rmsd(&transform, mobile, fixed),
            });
        }
        let within = d2.iter().filter(|x| x.0 <= cutoff2).count();
        let keep = ((d2.len() as f32 * 0.9) as usize).max((within + d2.len()) / 2);
        if keep < 3 {
            return None;
        }
        kept = d2[..keep].iter().map(|x| x.1).collect();
        kept.sort_unstable();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexview_core::glam::Quat;

    fn points() -> Vec<Vec3> {
        (0..20)
            .map(|i| {
                let t = i as f32 * 0.7;
                Vec3::new(t.cos() * 5.0, t.sin() * 5.0, t * 1.5)
            })
            .collect()
    }

    #[test]
    fn recovers_known_transform() {
        let fixed = points();
        let q = Quat::from_euler(flexview_core::glam::EulerRot::XYZ, 0.3, -1.1, 2.0);
        let t = Affine3A::from_rotation_translation(q, Vec3::new(4.0, -7.0, 12.0));
        let mobile: Vec<Vec3> = fixed.iter().map(|p| t.transform_point3(*p)).collect();
        let (fit, rmsd) = superpose(&mobile, &fixed).unwrap();
        assert!(rmsd < 1e-3, "{rmsd}");
        for (m, f) in mobile.iter().zip(&fixed) {
            assert!(fit.transform_point3(*m).distance(*f) < 1e-3);
        }
    }

    #[test]
    fn never_returns_a_reflection() {
        let fixed = points();
        let mirrored: Vec<Vec3> = fixed.iter().map(|p| Vec3::new(-p.x, p.y, p.z)).collect();
        let (fit, _) = superpose(&mirrored, &fixed).unwrap();
        assert!(fit.matrix3.determinant() > 0.0);
    }

    #[test]
    fn pruning_drops_outliers() {
        let fixed = points();
        let mut mobile = fixed.clone();
        mobile[3] += Vec3::new(9.0, 0.0, 0.0);
        mobile[11] += Vec3::new(0.0, -8.0, 0.0);
        let p = superpose_pruned(&mobile, &fixed, 2.0).unwrap();
        assert!(!p.kept.contains(&3) && !p.kept.contains(&11));
        assert!(p.rmsd < 1e-3);
        assert!(p.full_rmsd > 1.0);
    }
}
