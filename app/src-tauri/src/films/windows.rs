use super::Film;
use crate::media::{self, Kind};
use crate::state::Told;
use std::time::Duration;

pub fn pause(film: &Film, limit: Duration) -> Told {
    media::pause(film.id, limit)
}

pub fn play(film: &Film) {
    media::play(film.id);
}

/// A song in Media Player isn't a film. None without a player: then only its sound tells.
pub fn is_playing(film: &Film) -> Option<bool> {
    media::is_open(film.id).then(|| media::plays(film.id) == Some(Kind::Video))
}

/// A closed app has no player: we never open it again.
pub fn is_running(film: &Film) -> bool {
    media::is_open(film.id)
}
