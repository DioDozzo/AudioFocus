use super::Player;
use crate::media;
use crate::state::Told;
use std::time::Duration;

pub fn pause(player: Player, limit: Duration) -> Told {
    media::pause(player.bundle_id(), limit)
}

pub fn resume(player: Player) {
    media::play(player.bundle_id());
}

/// False if the fade didn't start, so the caller can resume normally.
pub fn fade_in(player: Player) -> bool {
    let id = player.bundle_id();
    crate::volume::fade_in(id, || media::play(id))
}

/// A closed app has no player: we never open it again.
pub fn is_running(player: Player) -> bool {
    media::is_open(player.bundle_id())
}

pub fn is_playing(player: Player) -> bool {
    media::plays(player.bundle_id()).is_some()
}

/// Windows tells what each app starts and stops.
pub fn listen() {
    media::listen(|change| {
        if let Some(&player) = super::PLAYERS.iter().find(|player| player.bundle_id() == change.app) {
            super::announced(player, change.started);
        }
    });
}
