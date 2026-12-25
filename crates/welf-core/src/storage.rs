// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared handling of menu save requests and local scores.

use std::io;

use serde::{Deserialize, Serialize};

use crate::game::{Game, MenuCommand};
use crate::levels::{LEVELS_PER_EPISODE, NUM_LEVELS};

/// The two independent records used by the game menu.
#[derive(Clone, Copy, Debug)]
pub enum Slot {
    /// The manually saved live game.
    Save,
    /// The local score table.
    Scores,
}

impl Slot {
    /// Stable key used for browser storage and desktop filenames.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Save => "welfenstein3d.save.v1",
            Self::Scores => "welfenstein3d.scores.v1",
        }
    }
}

/// Platform-specific access to the game's local storage.
pub trait Store {
    /// Read a record if it exists.
    ///
    /// # Errors
    ///
    /// Returns an error when the record cannot be accessed.
    fn read(&self, slot: Slot) -> io::Result<Option<String>>;

    /// Replace a record after its new contents are ready.
    ///
    /// # Errors
    ///
    /// Returns an error when the record cannot be written.
    fn write(&self, slot: Slot, value: &str) -> io::Result<()>;
}

/// One local run result.
#[derive(Debug, Deserialize, Serialize)]
struct RunScore {
    /// Final points earned in the run.
    points: u32,
    /// Index of the level where the run ended.
    level: usize,
}

/// Local score table and handling of menu I/O.
#[derive(Debug)]
pub struct MenuData {
    /// Best runs, ordered by score.
    scores: Vec<RunScore>,
}

impl MenuData {
    /// Read the local score table. Missing or invalid data starts an empty list.
    #[must_use]
    pub fn open(store: &impl Store) -> Self {
        let mut scores: Vec<RunScore> = store
            .read(Slot::Scores)
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        scores.retain(|score| score.points != 0 && score.level < NUM_LEVELS);
        scores.sort_by_key(|score| std::cmp::Reverse(score.points));
        scores.truncate(5);
        Self { scores }
    }

    /// Complete a pending save or load and record finished runs.
    pub fn update(&mut self, game: &mut Game, store: &impl Store) {
        match game.take_menu_command() {
            Some(MenuCommand::Save) => {
                let notice = match game.save_game() {
                    Ok(data) => {
                        if store.write(Slot::Save, &data).is_ok() {
                            "Game saved."
                        } else {
                            "Could not write the local save."
                        }
                    }
                    Err(error) => error,
                };
                game.set_menu_notice(notice);
            }
            Some(MenuCommand::Load) => match store.read(Slot::Save) {
                Ok(Some(data)) => {
                    if let Err(error) = game.load_game(&data) {
                        game.set_menu_notice(error);
                    }
                }
                Ok(None) => game.set_menu_notice("No saved game on this device."),
                Err(_) => game.set_menu_notice("Could not read the local save."),
            },
            None => {}
        }

        if let Some((points, level)) = game.take_finished_score() {
            self.scores.push(RunScore { points, level });
            self.scores.sort_by_key(|score| std::cmp::Reverse(score.points));
            self.scores.truncate(5);
            if let Ok(data) = serde_json::to_string(&self.scores) {
                let _ = store.write(Slot::Scores, &data);
            }
        }
    }

    /// Format the ranked score table for the browser and desktop menus.
    #[must_use]
    pub fn score_text(&self) -> String {
        if self.scores.is_empty() {
            return "Finish a run to record a local score.".into();
        }
        self.scores
            .iter()
            .enumerate()
            .map(|(index, score)| {
                format!(
                    "{} · {} points · E{} L{}",
                    index + 1,
                    score.points,
                    score.level / LEVELS_PER_EPISODE + 1,
                    score.level % LEVELS_PER_EPISODE + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
