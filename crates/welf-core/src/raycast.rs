// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Grid DDA raycasting.

use crate::map::TextureKind;
use crate::map::{Cell, LevelGrid};
use crate::math::{Vec2, distance};
use std::ops::Range;

/// Intersection of a ray with a visible wall or door surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    /// Ray parameter at the intersection, in tiles for a unit direction.
    pub distance: f32,
    /// Whether the hit face has its normal along the X axis.
    pub side_x: bool,
    /// Wall or door texture assigned to the hit face.
    pub texture: TextureKind,
    /// Horizontal texture coordinate before wall mirroring or door movement.
    pub wall_x: f32,
    /// Fraction of panel travel for a door hit, or zero for a wall.
    pub door_offset: f32,
    /// Column of the intersected map tile.
    pub tile_x: i32,
    /// Row of the intersected map tile.
    pub tile_y: i32,
    /// Ray direction components, for texture mirroring.
    pub dir_x: f32,
    /// Y component of the ray direction, used for texture mirroring.
    pub dir_y: f32,
}

/// Traverse grid cells to find the first wall or visible door panel.
#[must_use]
pub fn cast_ray(grid: &LevelGrid, origin: Vec2, dir: Vec2) -> Option<RayHit> {
    if dir.x.abs() < 1e-9 && dir.y.abs() < 1e-9 {
        return None;
    }
    let ray_dir_x = dir.x;
    let ray_dir_y = dir.y;
    let mut map_x = origin.x.floor() as i32;
    let mut map_y = origin.y.floor() as i32;

    let delta_dist_x = if ray_dir_x.abs() < 1e-9 { f32::INFINITY } else { (1.0 / ray_dir_x).abs() };
    let delta_dist_y = if ray_dir_y.abs() < 1e-9 { f32::INFINITY } else { (1.0 / ray_dir_y).abs() };

    let (step_x, side_dist_x) = if ray_dir_x < 0.0 {
        (-1, (origin.x - map_x as f32) * delta_dist_x)
    } else {
        (1, ((map_x as f32 + 1.0) - origin.x) * delta_dist_x)
    };
    let (step_y, side_dist_y) = if ray_dir_y < 0.0 {
        (-1, (origin.y - map_y as f32) * delta_dist_y)
    } else {
        (1, ((map_y as f32 + 1.0) - origin.y) * delta_dist_y)
    };

    let (mut side_dist_x, mut side_dist_y) = (side_dist_x, side_dist_y);
    loop {
        let (dist, entered_x) = if side_dist_x < side_dist_y {
            let dist = side_dist_x;
            side_dist_x += delta_dist_x;
            map_x += step_x;
            (dist, true)
        } else {
            let dist = side_dist_y;
            side_dist_y += delta_dist_y;
            map_y += step_y;
            (dist, false)
        };
        let (texture, side_x, distance, door_offset, texture_origin) =
            match grid.cell_at(map_x, map_y)? {
                Cell::Empty | Cell::Switch(_) => continue,
                Cell::Wall(texture) => (texture, entered_x, dist, 0.0, 0.0),
                Cell::MovingWall => {
                    let interval = dist..side_dist_x.min(side_dist_y);
                    let Some((texture, side, distance, origin_along)) =
                        cast_sliding_wall(grid, origin, dir, interval)
                    else {
                        continue;
                    };
                    (texture, side, distance, 0.0, origin_along)
                }
                Cell::Door(_, idx) => {
                    let door = &grid.doors[idx];
                    let vertical = door.vertical.unwrap_or(entered_x);
                    let panel_dist = if vertical {
                        (map_x as f32 + 0.5 - origin.x) / ray_dir_x
                    } else {
                        (map_y as f32 + 0.5 - origin.y) / ray_dir_y
                    };
                    if !(dist..side_dist_x.min(side_dist_y)).contains(&panel_dist) {
                        continue;
                    }
                    (door.texture, vertical, panel_dist, door.offset, 0.0)
                }
            };
        let along_face =
            if side_x { origin.y + distance * ray_dir_y } else { origin.x + distance * ray_dir_x }
                - texture_origin;
        let wall_x = along_face - along_face.floor();
        if wall_x < door_offset {
            continue;
        }
        return Some(RayHit {
            distance,
            side_x,
            texture,
            wall_x,
            door_offset,
            tile_x: map_x,
            tile_y: map_y,
            dir_x: ray_dir_x,
            dir_y: ray_dir_y,
        });
    }
}

/// Intersect the actual moving wall within the current DDA cell.
fn cast_sliding_wall(
    grid: &LevelGrid,
    origin: Vec2,
    dir: Vec2,
    cell: Range<f32>,
) -> Option<(TextureKind, bool, f32, f32)> {
    // DDA accumulates tile distances, so its boundaries can differ slightly
    // from the direct slab intersection at a shared face.
    const EDGE_EPSILON: f32 = 1e-4;
    let (corner, texture) = grid.sliding_wall()?;
    let (near_x, far_x) = axis_interval(origin.x, dir.x, corner.x)?;
    let (near_y, far_y) = axis_interval(origin.y, dir.y, corner.y)?;
    let near = near_x.max(near_y);
    if near > far_x.min(far_y)
        || near < cell.start - EDGE_EPSILON
        || near >= cell.end + EDGE_EPSILON
    {
        return None;
    }
    let side_x = near_x >= near_y;
    let texture_origin = if side_x { corner.y } else { corner.x };
    Some((texture, side_x, near.max(cell.start), texture_origin))
}

/// Return the ray interval inside a unit-length slab on one axis.
fn axis_interval(origin: f32, direction: f32, min: f32) -> Option<(f32, f32)> {
    let max = min + 1.0;
    if direction.abs() < 1e-9 {
        return (min..=max).contains(&origin).then_some((f32::NEG_INFINITY, f32::INFINITY));
    }
    let a = (min - origin) / direction;
    let b = (max - origin) / direction;
    Some((a.min(b), a.max(b)))
}

/// Check the tiles sampled along the segment for an obstruction.
#[must_use]
pub fn line_of_sight(grid: &LevelGrid, from: Vec2, to: Vec2) -> bool {
    let d = to - from;
    let len = d.length();
    if len < 1e-6 {
        return true;
    }
    let steps = (len / 0.2).ceil() as i32;
    for i in 1..steps {
        let t = i as f32 / steps as f32;
        let p = from + d * t;
        if grid.is_blocking(p.x.floor() as i32, p.y.floor() as i32) {
            return false;
        }
    }
    true
}

/// Ray parameter of the first surface, or `f32::MAX` if no surface is hit.
#[must_use]
pub fn wall_distance(grid: &LevelGrid, origin: Vec2, dir: Vec2) -> f32 {
    cast_ray(grid, origin, dir).map_or(f32::MAX, |hit| hit.distance)
}

/// Euclidean distance between two world positions.
#[must_use]
pub fn dist(origin: Vec2, point: Vec2) -> f32 {
    distance(origin.x, origin.y, point.x, point.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::LevelGrid;

    const MAP: [&str; 5] = ["#####", "#...#", "#.#.#", "#...#", "#####"];

    #[test]
    fn ray_hits_east_wall_with_correct_distance() {
        let grid = LevelGrid::parse(&MAP);
        let hit = cast_ray(&grid, Vec2::new(1.5, 1.5), Vec2::new(1.0, 0.0)).unwrap();
        assert_eq!((hit.tile_x, hit.tile_y), (4, 1));
        assert!(hit.side_x);
        assert!((hit.distance - 2.5).abs() < 1e-5);
    }

    #[test]
    fn los_blocked_by_pillar_and_clear_across_open_room() {
        let grid = LevelGrid::parse(&MAP);
        assert!(!line_of_sight(&grid, Vec2::new(1.5, 2.5), Vec2::new(3.5, 2.5)));
        assert!(line_of_sight(&grid, Vec2::new(1.5, 1.5), Vec2::new(3.5, 1.5)));
    }

    #[test]
    fn open_door_no_longer_stops_ray() {
        let map = ["#####", "#.D.#", "#####"];
        let mut grid = LevelGrid::parse(&map);
        let idx = grid.door_index_at(2, 1).unwrap();
        let hit = cast_ray(&grid, Vec2::new(1.5, 1.5), Vec2::new(1.0, 0.0)).unwrap();
        assert_eq!(hit.tile_x, 2, "closed door stops the ray");
        grid.open_door(idx);
        grid.update_doors(1.0, |_| false);
        let hit = cast_ray(&grid, Vec2::new(1.5, 1.5), Vec2::new(1.0, 0.0)).unwrap();
        assert_eq!(hit.tile_x, 4, "open door lets the ray through");
    }

    #[test]
    fn encoded_doors_keep_their_axis_and_slide_across_the_hit_point() {
        let mut tiles = vec![0; 64 * 64];
        tiles[2 * 64 + 2] = 92;
        tiles[4 * 64 + 4] = 101;
        tiles[2 * 64 + 3] = 1;
        let mut grid = LevelGrid::from_tiles(&tiles);

        // An oblique ray enters through the north edge of the vertical door tile.
        let hit = cast_ray(&grid, Vec2::new(1.75, 1.5), Vec2::new(1.0, 0.75)).unwrap();
        assert!(hit.side_x);
        assert_eq!(hit.texture, TextureKind::LockedDoor);
        assert!((hit.distance - 0.75).abs() < 1e-5);
        assert!((hit.wall_x - 0.0625).abs() < 1e-5);

        let hit = cast_ray(&grid, Vec2::new(4.5, 5.5), Vec2::new(0.0, -1.0)).unwrap();
        assert!(!hit.side_x);
        assert_eq!(hit.texture, TextureKind::ExitDoor);
        assert!((hit.distance - 1.0).abs() < 1e-5);

        let idx = grid.door_index_at(2, 2).unwrap();
        grid.doors[idx].offset = 0.8;
        let through_gap = cast_ray(&grid, Vec2::new(1.5, 2.25), Vec2::new(1.0, 0.0)).unwrap();
        assert_eq!(through_gap.tile_x, 3);
        let panel = cast_ray(&grid, Vec2::new(1.5, 2.9), Vec2::new(1.0, 0.0)).unwrap();
        assert_eq!(panel.tile_x, 2);
        assert!((panel.wall_x - panel.door_offset - 0.1).abs() < 1e-5);
    }
}
