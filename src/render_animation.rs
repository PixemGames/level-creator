use ldtk_core::{Direction, Project, StartMode, TileAnimation};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub(crate) fn request_repaint_after_ms(ctx: &eframe::egui::Context, delay_ms: f64) {
    let Ok(delay) = Duration::try_from_secs_f64(delay_ms / 1000.) else {
        return;
    };
    // egui subtracts the predicted frame interval before sending the native wakeup.
    // Here the delay already measures the time to the next visible change.
    let lead = ctx.input(|i| Duration::try_from_secs_f32(i.predicted_dt).unwrap_or_default());
    if let Some(request) = delay.checked_add(lead)
        && Instant::now().checked_add(request).is_some()
    {
        ctx.request_repaint_after(request);
    }
}

/// The validated definitions are compiled once per project definition change.
pub(crate) struct AnimationCache {
    pub(super) atlases: HashMap<i64, HashMap<i64, Timeline>>,
}

impl AnimationCache {
    pub(crate) fn new(project: &Project) -> Self {
        let mut atlases = HashMap::<_, HashMap<_, _>>::new();
        for animation in project.tile_animations().animations {
            atlases
                .entry(animation.tileset_uid)
                .or_default()
                .insert(animation.base_tile_id, Timeline::new(&animation));
        }
        Self { atlases }
    }
}

pub(crate) struct Timeline {
    mode: StartMode,
    atlas_uid: i64,
    base_tile: i64,
    frames: Vec<(u128, i64)>,
    changes: Vec<u128>,
    cycle_ms: u128,
}

pub(crate) struct Sample {
    pub index: usize,
    pub tile_id: i64,
    pub next_frame_ms: f64,
    pub next_change_ms: Option<f64>,
}

impl Timeline {
    /// Call only for non-empty sequences with validated, positive frame durations.
    pub(crate) fn new(animation: &TileAnimation) -> Self {
        let mut cycle_ms = 0;
        let mut frames = Vec::with_capacity(animation.frames.len());
        let mut changes = Vec::new();
        for (index, frame) in animation.frames.iter().enumerate() {
            cycle_ms += u128::from(frame.duration_ms);
            frames.push((cycle_ms, frame.tile_id));
            if frame.tile_id != animation.frames[(index + 1) % animation.frames.len()].tile_id {
                changes.push(cycle_ms);
            }
        }
        Self {
            mode: animation.start_mode,
            atlas_uid: animation.tileset_uid,
            base_tile: animation.base_tile_id,
            frames,
            changes,
            cycle_ms,
        }
    }

    pub(crate) fn frame_start_ms(&self, index: usize) -> f64 {
        index
            .checked_sub(1)
            .and_then(|i| self.frames.get(i))
            .map_or(0., |frame| frame.0 as f64)
    }

    pub(crate) fn sample_sync(&self, clock_ms: f64) -> Sample {
        self.sample_delayed(clock_ms, 0, 1)
    }

    pub(crate) fn sample(
        &self,
        clock_ms: f64,
        level_uid: i64,
        layer_uid: i64,
        cell: [i64; 2],
    ) -> Sample {
        match self.mode {
            StartMode::Sync => self.sample_sync(clock_ms),
            StartMode::Directional {
                direction,
                cells_per_cycle,
            } => {
                let (coord, reverse) = match direction {
                    Direction::Right => (cell[0], false),
                    Direction::Left => (cell[0], true),
                    Direction::Down => (cell[1], false),
                    Direction::Up => (cell[1], true),
                };
                let n = i64::from(cells_per_cycle);
                let row = coord.rem_euclid(n);
                let row = if reverse { (-row).rem_euclid(n) } else { row };
                self.sample_delayed(clock_ms, row as u64, cells_per_cycle as u64)
            }
            StartMode::RandomStart => {
                let offset = self.random_phase(level_uid, layer_uid, cell);
                self.sample_delayed(clock_ms, u64::from(offset), 1 << 32)
            }
        }
    }

    pub(crate) fn sample_preview(&self, clock_ms: f64, cell: [i64; 2]) -> Sample {
        if matches!(self.mode, StartMode::RandomStart) {
            // Anchor the local preview to the selected frame even for random playback.
            let phase = self
                .random_phase(0, 0, cell)
                .wrapping_sub(self.random_phase(0, 0, [0, 0]));
            self.sample_delayed(clock_ms, u64::from(phase), 1 << 32)
        } else {
            self.sample(clock_ms, 0, 0, cell)
        }
    }

    fn random_phase(&self, level_uid: i64, layer_uid: i64, cell: [i64; 2]) -> u32 {
        // Fixed SplitMix64 mixing keeps phases reproducible across processes and targets.
        let mut state = 0x9e3779b97f4a7c15_u64;
        for value in [
            level_uid,
            layer_uid,
            self.atlas_uid,
            self.base_tile,
            cell[0],
            cell[1],
        ] {
            state = state
                .wrapping_add(value as u64)
                .wrapping_add(0x9e3779b97f4a7c15);
            state = (state ^ (state >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            state = (state ^ (state >> 27)).wrapping_mul(0x94d049bb133111eb);
            state ^= state >> 31;
        }
        (state >> 32) as u32
    }

    fn sample_delayed(&self, clock_ms: f64, numerator: u64, denominator: u64) -> Sample {
        let total = self.cycle_ms;
        let elapsed = clock_ms as u128;
        let mut whole = if elapsed < total {
            elapsed
        } else {
            elapsed % total
        };
        let mut fraction = clock_ms.fract();
        if numerator != 0 {
            // Split the rational delay before multiplication, so even u64::MAX millisecond
            // frames keep their boundaries and a nonintegral delay never rounds to a row.
            let n = u128::from(numerator);
            let d = u128::from(denominator);
            let remainder = (total % d) * n;
            let mut delay = total / d * n + remainder / d;
            fraction -= (remainder % d) as f64 / denominator as f64;
            if fraction < 0. {
                delay += 1;
                fraction += 1.;
            }
            whole = if whole >= delay {
                whole - delay
            } else {
                total - (delay - whole)
            };
        }
        let index = self.frames.partition_point(|&(end, _)| end <= whole);
        let (end, tile_id) = self.frames[index];
        let next_change_ms = self.changes.first().map(|first| {
            let i = self.changes.partition_point(|end| *end <= whole);
            let delta = self
                .changes
                .get(i)
                .map_or_else(|| (total - whole) + first, |end| end - whole);
            delta as f64 - fraction
        });
        Sample {
            index,
            tile_id,
            next_frame_ms: (end - whole) as f64 - fraction,
            next_change_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ldtk_core::{AnimationFrame, Direction};

    fn build(mode: StartMode, frames: &[(i64, u64)]) -> Timeline {
        Timeline::new(&TileAnimation {
            display_name: None,
            tileset_uid: 7,
            base_tile_id: 32,
            start_mode: mode,
            frames: frames
                .iter()
                .map(|(tile_id, duration_ms)| AnimationFrame {
                    tile_id: *tile_id,
                    duration_ms: *duration_ms,
                })
                .collect(),
        })
    }

    #[test]
    fn waterfall_uses_half_open_frames_local_cells_and_fractional_row_delays() {
        let waterfall = |direction, cells_per_cycle| {
            build(
                StartMode::Directional {
                    direction,
                    cells_per_cycle,
                },
                &[(48, 100), (49, 100), (50, 600)],
            )
        };
        let down = waterfall(Direction::Down, 4);
        for (row, clock, id, until) in [
            (0, 0., 48, 100.),
            (0, 100., 49, 100.),
            (0, 200., 50, 600.),
            (1, 0., 50, 200.),
            (1, 199., 50, 1.),
            (1, 200., 48, 100.),
            (1, 300., 49, 100.),
            (2, 400., 48, 100.),
            (3, 600., 48, 100.),
            (4, 800., 48, 100.),
            (-1, 600., 48, 100.),
        ] {
            for x in [-11, 0, 99] {
                let sample = down.sample(clock, 1, 2, [x, row]);
                assert_eq!((sample.tile_id, sample.next_change_ms), (id, Some(until)));
            }
        }
        let left = waterfall(Direction::Left, 3);
        let before = left.sample(266.5, 1, 2, [-1, 9]);
        assert_eq!(before.tile_id, 50);
        assert!((before.next_change_ms.unwrap() - 1. / 6.).abs() < 1e-9);
        assert_eq!(left.sample(267., 1, 2, [-1, 9]).tile_id, 48);
        assert_eq!(
            waterfall(Direction::Up, 4)
                .sample(200., 1, 2, [0, -1])
                .tile_id,
            48
        );
        assert_eq!(
            waterfall(Direction::Right, 4)
                .sample(200., 1, 2, [1, 0])
                .tile_id,
            48
        );
    }

    #[test]
    fn repeated_adjacent_frames_only_wake_map_when_image_changes() {
        let t = build(StartMode::Sync, &[(1, 25), (1, 15), (2, 60), (1, 20)]);
        for (clock, index, until) in [
            (0., 0, 40.),
            (25., 1, 15.),
            (99., 2, 1.),
            (100., 3, 60.),
            (119., 3, 41.),
        ] {
            let s = t.sample(clock, 1, 2, [0, 0]);
            assert_eq!((s.index, s.next_change_ms), (index, Some(until)));
        }
        assert_eq!(t.frame_start_ms(2), 40.);
        assert_eq!(t.sample_sync(10.).next_frame_ms, 15.);
        assert_eq!(
            build(StartMode::Sync, &[(7, 20), (7, 90)])
                .sample_sync(15.)
                .next_change_ms,
            None
        );
    }

    #[test]
    fn random_start_is_stable_per_placement_and_preview_origin_plays_selected_frame() {
        let make = || build(StartMode::RandomStart, &[(7, 100), (8, 200), (9, 150)]);
        let t = make();
        let s = |l, z, x| t.sample(35., l, z, [x, 4]).next_change_ms.unwrap();
        assert_eq!(
            s(11, 12, 5),
            make().sample(35., 11, 12, [5, 4]).next_change_ms.unwrap()
        );
        assert_ne!(s(11, 12, 5), s(11, 12, 6));
        assert_ne!(s(11, 12, 5), s(11, 13, 5));
        assert_ne!(s(11, 12, 5), s(12, 12, 5));
        assert_eq!(t.sample_preview(t.frame_start_ms(2), [0, 0]).index, 2);
    }
}
