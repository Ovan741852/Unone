//! Presentation-only selection; shared asset validation, and what a camera sees, live in Core.
pub use unone_engine::sight::View;

pub fn validate(p: &[f32], uv: &[f32], i: &[u32]) -> Result<(), String> {
    unone_engine::validate_mesh_geometry(p, uv, i).map_err(|e| e.to_string())
}
pub fn levels(value: &serde_json::Value) -> Result<Vec<unone_engine::MeshLod>, String> {
    let mesh: unone_engine::MeshAsset =
        serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    mesh.validate().map_err(|e| e.to_string())?;
    Ok(mesh.lods)
}
pub fn select(position: [f32; 3], camera: [f32; 3], distances: &[f32]) -> usize {
    let d = position
        .iter()
        .zip(camera)
        .map(|(p, c)| (p - c) * (p - c))
        .sum::<f32>();
    distances.iter().take_while(|v| d >= **v * **v).count()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distance_boundaries() {
        assert_eq!(select([0.; 3], [9., 0., 0.], &[10., 20.]), 0);
        assert_eq!(select([0.; 3], [10., 0., 0.], &[10., 20.]), 1);
        assert_eq!(select([0.; 3], [20., 0., 0.], &[10., 20.]), 2);
    }
    #[test]
    fn malformed_geometry_fails() {
        assert!(validate(&[0.; 9], &[0.; 6], &[0, 1, 4]).is_err());
        assert!(validate(&[f32::NAN; 9], &[0.; 6], &[0, 1, 2]).is_err());
    }
}
