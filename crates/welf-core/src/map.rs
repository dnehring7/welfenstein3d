// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Tile grid and door mechanics.
//!
//! Tile collision treats a door as solid while its [`Door::offset`] is below
//! [`DOOR_BLOCK_THRESHOLD`]. Ray hits use the visible door panel.
//! Doors come in three flavours: plain `D`, key-locked `K`, and exit `X`
//! (exit doors may require the ledger on the final level). Switches (`s`)
//! are floor tiles that open every linked door when pressed.

use crate::math::Vec2;

/// Minimum door opening at which the tile allows movement.
pub const DOOR_BLOCK_THRESHOLD: f32 = 0.75;
/// Map arrow directions in the order encoded by object IDs 90 through 97.
pub(crate) const PATROL_DIRECTIONS: [(i32, i32); 8] =
    [(1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1)];

/// Which texture a wall or door cell renders with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextureKind {
    /// VSWAP wall page for a map tile id (1-63, MAXWALLTILES = 64).
    Wall(u8),
    /// Texture for an ordinary sliding door.
    Door,
    /// Texture for a locked door panel.
    LockedDoor,
    /// Texture for an exit door panel.
    ExitDoor,
}

impl TextureKind {
    /// Map a tile id to its texture kind. Wall tiles 1-63; door
    /// tiles 90-101 are handled by door logic, not walls.
    #[must_use]
    pub const fn from_wall_tile(tile: u8) -> Self {
        Self::Wall(tile)
    }
}
/// Seconds a door waits before closing itself.
pub const DOOR_AUTO_CLOSE_DELAY: f32 = 3.0;
/// Seconds required to move a door through its full range.
pub const DOOR_TRAVEL_TIME: f32 = 0.45;

/// Tile contents and references to interactive state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Cell {
    /// Empty floor that allows movement.
    Empty,
    /// Solid wall with the specified texture.
    Wall(TextureKind),
    /// One of the tiles reserved by a sliding secret wall.
    MovingWall,
    /// Sliding door with its texture and index into the door table.
    Door(TextureKind, usize),
    /// Switch floor tile; `index` locates its [`Switch`] state.
    Switch(usize),
}

/// Gameplay behavior of a sliding door.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DoorKind {
    /// Ordinary door that can be used without a key.
    Plain,
    /// Door that requires the level's key.
    KeyLocked,
    /// Door leading to level completion.
    Exit,
}

/// Extra condition associated with an exit door.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExitReq {
    /// Exit without an extra condition.
    None,
    /// Exit tagged as requiring a key.
    Key,
    /// Exit tagged as requiring the ledger.
    Ledger,
}

/// Sliding door state and its tile location.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Door {
    /// Door tile column.
    pub x: u32,
    /// Door tile row.
    pub y: u32,
    /// Interaction behavior of the door.
    pub kind: DoorKind,
    /// Texture used for the visible door panel.
    pub texture: TextureKind,
    /// Vertical panels face along X. ASCII tiles have no encoded orientation.
    pub vertical: Option<bool>,
    /// Fraction of the panel's travel, from closed at zero to fully open at one.
    pub offset: f32,
    /// Whether the panel is currently moving toward fully open.
    pub opening: bool,
    /// Seconds remaining before automatic closing is allowed.
    pub close_timer: f32,
    /// Exit doors stay open once used (no auto-close).
    pub latched: bool,
    /// What an exit door requires (None for non-exit doors).
    pub exit_req: ExitReq,
}

impl Door {
    /// Create a closed door with the default exit requirement.
    #[must_use]
    pub const fn new(x: u32, y: u32, kind: DoorKind) -> Self {
        Self::with_req(x, y, kind, ExitReq::None)
    }

    /// Create a closed door with an explicit exit requirement.
    #[must_use]
    pub const fn with_req(x: u32, y: u32, kind: DoorKind, exit_req: ExitReq) -> Self {
        let texture = match kind {
            DoorKind::Plain => TextureKind::Door,
            DoorKind::KeyLocked => TextureKind::LockedDoor,
            DoorKind::Exit => TextureKind::ExitDoor,
        };
        Self {
            x,
            y,
            kind,
            texture,
            vertical: None,
            offset: 0.0,
            opening: false,
            close_timer: 0.0,
            latched: false,
            exit_req,
        }
    }

    /// Whether the panel is closed enough to block tile movement.
    #[must_use]
    pub const fn blocks(self) -> bool {
        self.offset < DOOR_BLOCK_THRESHOLD
    }

    /// Whether this door is of the key-locked kind.
    #[must_use]
    pub const fn requires_key(self) -> bool {
        matches!(self.kind, DoorKind::KeyLocked)
    }

    /// Whether the door marks a level exit.
    #[must_use]
    pub const fn is_exit(self) -> bool {
        matches!(self.kind, DoorKind::Exit)
    }
}

/// Floor switch and the door indices it controls.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Switch {
    /// Switch tile column.
    pub x: u32,
    /// Switch tile row.
    pub y: u32,
    /// Door indices this switch opens.
    pub door_indices: Vec<usize>,
    /// Whether the switch has already been activated.
    pub pressed: bool,
}

/// Secret wall moving between two adjacent tiles.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct WallSlide {
    /// Index of the tile the wall is leaving.
    from: usize,
    /// Index of the next reserved tile.
    to: usize,
    /// Cardinal direction of travel.
    direction: (i32, i32),
    /// Fraction of the current tile traversed.
    progress: f32,
    /// Whether a second step can be attempted.
    can_continue: bool,
    /// Wall texture carried through the slide.
    texture: TextureKind,
}

/// Rectangular tile map and state for its interactive tiles.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LevelGrid {
    /// Map width in tiles.
    pub width: u32,
    /// Map height in tiles.
    pub height: u32,
    /// Tiles in row-major order.
    cells: Vec<Cell>,
    /// Raw patrol arrow codes indexed by map cell.
    patrol_arrows: Vec<u16>,
    /// Which wall tiles may be moved by an interaction.
    push_walls: Vec<bool>,
    /// Floor tiles identifying an elevator that leads to the secret level.
    secret_elevators: Vec<bool>,
    /// The secret wall currently moving, if one has been pushed.
    wall_slide: Option<WallSlide>,
    /// Door state indexed by the door cells.
    pub doors: Vec<Door>,
    /// Switch state indexed by the switch cells.
    pub switches: Vec<Switch>,
}

impl LevelGrid {
    /// Validate dimensions and cell references before accepting a saved grid.
    pub(crate) fn valid_snapshot(&self) -> bool {
        self.height == 64
            && self.width == 64
            && self.cells.len() == 4096
            && self.push_walls.len() <= self.cells.len()
            && self.secret_elevators.len() <= self.cells.len()
            && self.patrol_arrows.len() <= self.cells.len()
            && self.cells.iter().enumerate().all(|(index, cell)| match *cell {
                Cell::Door(_, door) => self.doors.get(door).is_some_and(|door| {
                    self.index_at(door.x as i32, door.y as i32) == Some(index)
                        && (0.0..=1.0).contains(&door.offset)
                }),
                Cell::Switch(switch) => self.switches.get(switch).is_some_and(|switch| {
                    self.index_at(switch.x as i32, switch.y as i32) == Some(index)
                }),
                Cell::Wall(TextureKind::Wall(tile)) => (1..=63).contains(&tile),
                Cell::Wall(_) => false,
                Cell::MovingWall => self.wall_slide.is_some_and(|wall| {
                    (wall.from == index || wall.to == index)
                        && self.cells.get(wall.from) == Some(&Cell::MovingWall)
                        && self.cells.get(wall.to) == Some(&Cell::MovingWall)
                        && (0.0..1.0).contains(&wall.progress)
                        && matches!(wall.texture, TextureKind::Wall(1..=63))
                        && matches!(wall.direction, (1 | -1, 0) | (0, 1 | -1))
                }),
                Cell::Empty => true,
            })
            && self.wall_slide.is_none_or(|wall| {
                self.cells.get(wall.from) == Some(&Cell::MovingWall)
                    && self.cells.get(wall.to) == Some(&Cell::MovingWall)
            })
    }

    /// Parse an ASCII map. Legend:
    /// `#` stone, `B` brick, `T` timber, `I` iron bars, `g` sign wall
    /// `D` plain door, `K` key-locked door, `X` exit door, `s` switch,
    /// `.` floor. Spawn markers are extracted by the caller.
    #[cfg(test)]
    #[must_use]
    pub fn parse<S: AsRef<str>>(rows: &[S]) -> Self {
        let rows: Vec<&str> = rows.iter().map(std::convert::AsRef::as_ref).collect();
        let height = rows.len() as u32;
        let width = rows.iter().map(|r| r.len() as u32).max().unwrap_or(0);
        let mut cells = vec![Cell::Empty; (width * height) as usize];
        let mut doors = Vec::new();
        let mut switch_tiles: Vec<(u32, u32)> = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate() {
                let cell = match ch {
                    '#' => Cell::Wall(TextureKind::Wall(1)),
                    'B' => Cell::Wall(TextureKind::Wall(2)),
                    'T' => Cell::Wall(TextureKind::Wall(3)),
                    'I' => Cell::Wall(TextureKind::Wall(4)),
                    'g' => Cell::Wall(TextureKind::Wall(5)),
                    'D' => {
                        let idx = doors.len();
                        doors.push(Door::new(x as u32, y as u32, DoorKind::Plain));
                        Cell::Door(TextureKind::Door, idx)
                    }
                    'K' => {
                        let idx = doors.len();
                        doors.push(Door::new(x as u32, y as u32, DoorKind::KeyLocked));
                        Cell::Door(TextureKind::LockedDoor, idx)
                    }
                    'X' => {
                        let idx = doors.len();
                        doors.push(Door::new(x as u32, y as u32, DoorKind::Exit));
                        Cell::Door(TextureKind::ExitDoor, idx)
                    }
                    's' => {
                        switch_tiles.push((x as u32, y as u32));
                        Cell::Empty // filled after doors are known
                    }
                    _ => Cell::Empty,
                };
                cells[y * width as usize + x] = cell;
            }
        }
        for y in 0..height {
            for x in 0..width {
                if x >= rows[y as usize].len() as u32 {
                    cells[y as usize * width as usize + x as usize] =
                        Cell::Wall(TextureKind::Wall(1));
                }
            }
        }
        // Switches open every door in the same level that is not a plain
        // exit door they would trivially unlock: in practice each level has
        // at most one switch-linked door set; link the switch to all doors
        // whose kind is KeyLocked (secret/service doors) — levels with a
        // single switch use 's' only for the secret detour / sluice.
        let switches: Vec<Switch> = switch_tiles
            .into_iter()
            .map(|(x, y)| Switch {
                x,
                y,
                door_indices: doors
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| matches!(d.kind, DoorKind::KeyLocked))
                    .map(|(i, _)| i)
                    .collect(),
                pressed: false,
            })
            .collect();
        for sw in &switches {
            cells[sw.y as usize * width as usize + sw.x as usize] = Cell::Switch(sw.x as usize);
        }
        // Fix switch cell index to position in switches vec.
        let mut remap: Vec<(u32, u32, usize)> = Vec::new();
        for (i, sw) in switches.iter().enumerate() {
            remap.push((sw.x, sw.y, i));
        }
        for (x, y, i) in remap {
            cells[y as usize * width as usize + x as usize] = Cell::Switch(i);
        }
        Self {
            width,
            height,
            cells,
            patrol_arrows: Vec::new(),
            push_walls: Vec::new(),
            secret_elevators: Vec::new(),
            wall_slide: None,
            doors,
            switches,
        }
    }

    /// Translate signed tile coordinates into a cell index within the grid.
    const fn index_at(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            None
        } else {
            Some(y as usize * self.width as usize + x as usize)
        }
    }

    /// Look up a tile by signed coordinates, returning `None` outside the grid.
    #[must_use]
    pub fn cell_at(&self, x: i32, y: i32) -> Option<Cell> {
        self.index_at(x, y).map(|index| self.cells[index])
    }

    /// Whether the tile blocks movement, treating space outside the grid as solid.
    #[must_use]
    pub fn is_blocking(&self, x: i32, y: i32) -> bool {
        match self.cell_at(x, y) {
            Some(Cell::Empty | Cell::Switch(_)) => false,
            Some(Cell::Door(_, idx)) => self.doors[idx].blocks(),
            _ => true,
        }
    }

    /// Look up the door table index at the given tile, if present.
    #[must_use]
    pub fn door_index_at(&self, x: i32, y: i32) -> Option<usize> {
        match self.cell_at(x, y) {
            Some(Cell::Door(_, idx)) => Some(idx),
            _ => None,
        }
    }

    /// Extract patrol arrows and pushwall markers from the original object plane.
    pub(crate) fn load_object_markers(&mut self, objects: &[u16]) {
        self.patrol_arrows = objects
            .iter()
            .take(self.cells.len())
            .map(|&tile| if (90..=97).contains(&tile) { tile } else { 0 })
            .collect();
        self.push_walls = self
            .cells
            .iter()
            .zip(objects)
            .map(|(cell, &object)| object == 98 && matches!(cell, Cell::Wall(_)))
            .collect();
    }

    /// Read the heading change encoded by a patrol arrow at this tile.
    pub(crate) fn patrol_turn(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        self.cell_at(x, y)?;
        let tile = *self.patrol_arrows.get(y as usize * self.width as usize + x as usize)?;
        PATROL_DIRECTIONS.get(usize::from(tile.checked_sub(90)?)).copied()
    }

    /// Look up the switch table index at the given tile, if present.
    #[must_use]
    pub fn switch_index_at(&self, x: i32, y: i32) -> Option<usize> {
        match self.cell_at(x, y) {
            Some(Cell::Switch(idx)) => Some(idx),
            _ => None,
        }
    }

    /// Whether this tile is a secret elevator floor.
    pub(crate) fn secret_elevator_at(&self, x: i32, y: i32) -> bool {
        self.index_at(x, y).and_then(|i| self.secret_elevators.get(i)).copied().unwrap_or(false)
    }

    /// Check if the exit door opens into a secret elevator car.
    pub(crate) fn is_secret_elevator_door(&self, door: &Door) -> bool {
        let (x, y) = (door.x as i32, door.y as i32);
        let (dx, dy) = if door.vertical == Some(false) { (0, 1) } else { (1, 0) };
        self.secret_elevator_at(x + dx, y + dy) || self.secret_elevator_at(x - dx, y - dy)
    }

    /// Whether an interactive wall is still in its initial cell.
    pub(crate) fn can_push_wall(&self, x: i32, y: i32) -> bool {
        self.index_at(x, y).and_then(|i| self.push_walls.get(i)).copied().unwrap_or(false)
    }

    /// Tiles occupied by unpushed secret walls and secret elevator entrances.
    pub fn secret_passages(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let width = self.width as usize;
        let walls = self
            .push_walls
            .iter()
            .enumerate()
            .filter(|&(_, &marked)| marked)
            .map(move |(index, _)| ((index % width) as u32, (index / width) as u32));
        let elevators = self.doors.iter().filter_map(|door| {
            (door.is_exit() && self.is_secret_elevator_door(door)).then_some((door.x, door.y))
        });
        walls.chain(elevators)
    }

    /// Start sliding a marked wall into its free neighbor.
    pub(crate) fn push_wall(
        &mut self,
        x: i32,
        y: i32,
        direction: (i32, i32),
        occupied: impl Fn(i32, i32) -> bool,
    ) -> bool {
        if self.wall_slide.is_some() || !self.can_push_wall(x, y) {
            return false;
        }
        let Some(from) = self.index_at(x, y) else { return false };
        let Cell::Wall(texture) = self.cells[from] else { return false };
        let (nx, ny) = (x + direction.0, y + direction.1);
        let Some(to) = self.free_wall_destination(nx, ny, &occupied) else { return false };
        self.push_walls[from] = false;
        self.cells[from] = Cell::MovingWall;
        self.cells[to] = Cell::MovingWall;
        self.wall_slide =
            Some(WallSlide { from, to, direction, progress: 0.0, can_continue: true, texture });
        true
    }

    /// Find a destination without solid tiles or actors in the way.
    fn free_wall_destination(
        &self,
        x: i32,
        y: i32,
        occupied: impl Fn(i32, i32) -> bool,
    ) -> Option<usize> {
        let index = self.index_at(x, y)?;
        (self.cells[index] == Cell::Empty && !occupied(x, y)).then_some(index)
    }

    /// Advance the slide, releasing each tile as the wall leaves it.
    pub(crate) fn update_wall_slide(&mut self, dt: f32, occupied: impl Fn(i32, i32) -> bool) {
        let Some(mut wall) = self.wall_slide.take() else { return };
        wall.progress += dt / 0.85;
        while wall.progress >= 1.0 {
            self.cells[wall.from] = Cell::Empty;
            self.cells[wall.to] = Cell::Wall(wall.texture);
            if !wall.can_continue {
                return;
            }
            let (dx, dy) = wall.direction;
            let x = (wall.to % self.width as usize) as i32;
            let y = (wall.to / self.width as usize) as i32;
            let Some(to) = self.free_wall_destination(x + dx, y + dy, &occupied) else { return };
            wall.from = wall.to;
            wall.to = to;
            wall.progress -= 1.0;
            wall.can_continue = false;
            self.cells[wall.from] = Cell::MovingWall;
            self.cells[wall.to] = Cell::MovingWall;
        }
        self.wall_slide = Some(wall);
    }

    /// Current upper-left corner and texture of the sliding wall for ray tests.
    pub(crate) fn sliding_wall(&self) -> Option<(Vec2, TextureKind)> {
        let wall = self.wall_slide?;
        let x = (wall.from % self.width as usize) as f32;
        let y = (wall.from / self.width as usize) as f32;
        let (dx, dy) = wall.direction;
        Some((
            Vec2::new(x + dx as f32 * wall.progress, y + dy as f32 * wall.progress),
            wall.texture,
        ))
    }

    /// Build a grid from a 64x64 tile array in the GAMEMAPS format:
    /// values >= 107 are floors, 106 is the ambush marker (removed),
    /// 90-101 are doors, 1-63 are solid walls.
    /// Even door tiles define vertical panels that slide along Y. Odd door
    /// tiles define horizontal panels that slide along X.
    #[must_use]
    pub fn from_tiles(tiles: &[u16]) -> Self {
        let mut cells = vec![Cell::Empty; 4096];
        let mut doors = Vec::new();
        for (i, &tile) in tiles.iter().take(4096).enumerate() {
            let x = (i % 64) as u32;
            let y = (i / 64) as u32;
            if tile >= 107 || tile == 106 {
                // AREATILE floors (>= 107) and the AMBUSHTILE (106)
                // marker (removed after ScanInfoPlane, WL_GAME.C).
                cells[i] = Cell::Empty;
            } else if (90..=101).contains(&tile) {
                let idx = doors.len();
                let kind = match tile {
                    92 | 93 => DoorKind::KeyLocked,
                    100 | 101 => DoorKind::Exit,
                    _ => DoorKind::Plain,
                };
                let mut door = Door::new(x, y, kind);
                door.vertical = Some(tile % 2 == 0);
                if (94..=99).contains(&tile) {
                    door.texture = TextureKind::LockedDoor;
                }
                cells[i] = Cell::Door(door.texture, idx);
                doors.push(door);
            } else if tile != 0 {
                // Walls 1-63. The object plane identifies any pushable walls.
                cells[i] = Cell::Wall(TextureKind::from_wall_tile(tile as u8));
            } else {
                cells[i] = Cell::Empty;
            }
        }
        Self {
            width: 64,
            height: 64,
            cells,
            patrol_arrows: Vec::new(),
            push_walls: Vec::new(),
            secret_elevators: tiles.iter().take(4096).map(|&tile| tile == 107).collect(),
            wall_slide: None,
            doors,
            switches: Vec::new(),
        }
    }

    /// Start opening the specified door and reset its automatic close timer.
    pub fn open_door(&mut self, idx: usize) {
        if let Some(door) = self.doors.get_mut(idx) {
            door.opening = true;
            door.close_timer = DOOR_AUTO_CLOSE_DELAY;
            if door.is_exit() {
                door.latched = true;
            }
        }
    }

    /// Press a switch: opens all linked doors permanently.
    pub fn press_switch(&mut self, idx: usize) -> bool {
        if let Some(sw) = self.switches.get(idx) {
            if sw.pressed {
                return false;
            }
            let doors = sw.door_indices.clone();
            if let Some(sw) = self.switches.get_mut(idx) {
                sw.pressed = true;
            }
            for d in doors {
                if let Some(door) = self.doors.get_mut(d) {
                    door.opening = true;
                    door.latched = true;
                    door.close_timer = DOOR_AUTO_CLOSE_DELAY;
                }
            }
            true
        } else {
            false
        }
    }

    /// Advance the panels, holding occupied doors open. Return how many started closing.
    pub fn update_doors(&mut self, dt: f32, occupied: impl Fn(&Door) -> bool) -> usize {
        let step = dt / DOOR_TRAVEL_TIME;
        let mut closing = 0;
        for door in &mut self.doors {
            if door.opening {
                door.offset = (door.offset + step).min(1.0);
                if door.offset >= 1.0 {
                    door.opening = false;
                }
            } else if door.offset > 0.0 && !door.latched {
                door.close_timer -= dt;
                if door.close_timer <= 0.0 && !occupied(door) {
                    closing += usize::from(door.offset >= 1.0 && step > 0.0);
                    door.offset = (door.offset - step).max(0.0);
                }
            }
        }
        closing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: [&str; 5] = ["#####", "#.#.#", "#.D.#", "#...#", "#####"];

    #[test]
    fn pushwall_does_not_move_into_an_occupied_tile() {
        let mut grid = LevelGrid::parse(&["#######", "#..#..#", "#######"]);
        let mut objects = [0; 21];
        objects[10] = 98;
        grid.load_object_markers(&objects);
        assert!(!grid.push_wall(3, 1, (1, 0), |x, _| x == 4));
        assert!(grid.can_push_wall(3, 1));
        assert!(grid.push_wall(3, 1, (1, 0), |_, _| false));
        grid.update_wall_slide(0.9, |x, _| x == 5);
        assert_eq!(grid.cell_at(3, 1), Some(Cell::Empty));
        assert_eq!(grid.cell_at(4, 1), Some(Cell::Wall(TextureKind::Wall(1))));
        assert_eq!(grid.cell_at(5, 1), Some(Cell::Empty));
    }

    #[test]
    fn closed_door_blocks_and_open_door_passes() {
        let mut grid = LevelGrid::parse(&SMALL);
        assert!(grid.is_blocking(2, 2));
        let idx = grid.door_index_at(2, 2).expect("door at (2,2)");
        grid.open_door(idx);
        grid.update_doors(0.1, |_| false);
        assert!(grid.is_blocking(2, 2));
        grid.update_doors(1.0, |_| false);
        assert!(!grid.is_blocking(2, 2));
        assert_eq!(grid.doors[idx].offset, 1.0);
        assert_eq!(grid.update_doors(10.0, |_| true), 0);
        assert_eq!(grid.update_doors(0.1, |_| false), 1);
        assert_eq!(grid.update_doors(0.1, |_| false), 0);
    }

    #[test]
    fn walls_and_out_of_bounds_always_block() {
        let grid = LevelGrid::parse(&SMALL);
        assert!(grid.is_blocking(0, 0));
        assert!(grid.is_blocking(-1, 2));
        assert!(grid.is_blocking(99, 99));
        assert!(!grid.is_blocking(1, 1));
    }

    #[test]
    fn key_door_requires_key() {
        let grid = LevelGrid::parse(&["#####", "#.K.#", "#####"]);
        let idx = grid.door_index_at(2, 1).unwrap();
        assert!(grid.doors[idx].requires_key());
        assert!(!grid.doors[idx].is_exit());
    }

    #[test]
    fn exit_door_latches_open() {
        let mut grid = LevelGrid::parse(&["#####", "#.X.#", "#####"]);
        let idx = grid.door_index_at(2, 1).unwrap();
        grid.open_door(idx);
        assert!(grid.doors[idx].latched);
        grid.update_doors(1.0, |_| false);
        assert_eq!(grid.doors[idx].offset, 1.0);
        grid.update_doors(10.0, |_| false);
        assert_eq!(grid.doors[idx].offset, 1.0, "exit door stays open");
    }

    #[test]
    fn switch_opens_keyed_doors() {
        let mut grid = LevelGrid::parse(&["#######", "#.s.K.#", "#######"]);
        let sw = grid.switch_index_at(2, 1).expect("switch");
        assert!(grid.press_switch(sw));
        assert!(!grid.press_switch(sw), "second press is a no-op");
        let door = grid.doors.iter().find(|d| d.kind == DoorKind::KeyLocked).unwrap();
        assert!(door.opening || door.offset > 0.0 || door.latched);
    }
}
