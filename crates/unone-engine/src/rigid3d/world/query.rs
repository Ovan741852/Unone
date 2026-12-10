//! Ray, shape-cast and overlap queries against the physics world.
use super::*;

impl Query3DFilter {
    fn filter(&self, p: &PhysicsWorld3D) -> Result<QueryFilter<'static>, String> {
        Ok(QueryFilter {
            groups: Some(InteractionGroups::new(
                Group::from_bits_truncate(self.membership as u32),
                Group::from_bits_truncate(self.filter as u32),
            )),
            exclude_rigid_body: self.exclude.as_deref().map(|id| p.handle(id)).transpose()?,
            flags: if self.include_sensors {
                QueryFilterFlags::empty()
            } else {
                QueryFilterFlags::EXCLUDE_SENSORS
            },
            ..Default::default()
        })
    }
}

impl PhysicsWorld3D {
    pub fn raycast(&mut self, r: Ray3D) -> Result<Option<QueryHit3D>, String> {
        check(r.from)?;
        check(r.to)?;
        let dir = v(r.to) - v(r.from);
        if dir.norm_squared() == 0. {
            return Err("PHYSICS3D_QUERY_INVALID: ray segment must be nonzero".into());
        }
        let filter = r.filter.filter(self)?;
        self.refresh_queries();
        let ray = Ray::new(Point::from(v(r.from)), dir);
        Ok(self
            .query
            .cast_ray_and_get_normal(&self.bodies, &self.colliders, &ray, 1., true, filter)
            .map(|(h, hit)| QueryHit3D {
                id: self.names[&h].clone(),
                fraction: hit.time_of_impact,
                point: out(ray.point_at(hit.time_of_impact).coords),
                normal: out(hit.normal),
            }))
    }
    pub fn cast(&mut self, r: Cast3D) -> Result<Option<QueryHit3D>, String> {
        let p = pose(&r.pose)?;
        check(r.to)?;
        if matches!(r.shape, Shape3D::Trimesh { .. }) {
            return Err("PHYSICS3D_QUERY_INVALID: cast shape must be convex".into());
        }
        let shape = r.shape.build()?;
        let filter = r.filter.filter(self)?;
        self.refresh_queries();
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: 1.,
            ..Default::default()
        };
        Ok(self
            .query
            .cast_shape(
                &self.bodies,
                &self.colliders,
                &p,
                &(v(r.to) - v(r.pose.position)),
                &*shape,
                options,
                filter,
            )
            .map(|(h, hit)| QueryHit3D {
                id: self.names[&h].clone(),
                fraction: hit.time_of_impact,
                point: out(hit.witness1.coords),
                normal: out(*hit.normal1),
            }))
    }
    pub fn overlap(&mut self, r: Overlap3D) -> Result<Vec<String>, String> {
        let p = pose(&r.pose)?;
        if matches!(r.shape, Shape3D::Trimesh { .. }) {
            return Err("PHYSICS3D_QUERY_INVALID: overlap shape must be convex".into());
        }
        let shape = r.shape.build()?;
        let filter = r.filter.filter(self)?;
        self.refresh_queries();
        let mut ids = vec![];
        self.query.intersections_with_shape(
            &self.bodies,
            &self.colliders,
            &p,
            &*shape,
            filter,
            |h| {
                ids.push(self.names[&h].clone());
                true
            },
        );
        ids.sort();
        Ok(ids)
    }
}
