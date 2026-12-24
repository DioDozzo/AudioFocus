-- Resume the music from silence and bring the volume back up in about 1.5 seconds.
-- One script does everything, so the volume comes back even if AudioFocus quits or a video pauses the music
-- halfway. If the app is so slow that AudioFocus closes the script, AudioFocus puts the volume back.
-- APP_ID is replaced by music/macos.rs with the bundle ID of Spotify or Apple Music.
if application id "APP_ID" is not running then return
tell application id "APP_ID"
	set fullVolume to sound volume
	log "volume " & fullVolume -- before touching it, so AudioFocus can put it back
	try
		set sound volume to 0
		play
		log "playing" -- AudioFocus waits for this line, then goes on
		repeat with i from 1 to 14
			delay 0.1
			if application id "APP_ID" is not running then return
			set sound volume to (fullVolume * i) div 15
		end repeat
	end try
	if application id "APP_ID" is not running then return
	set sound volume to fullVolume
	delay 0.2
	-- Spotify often keeps one less than asked (50 becomes 49): without this, every fade lowers the volume
	if sound volume < fullVolume then set sound volume to fullVolume + 1
end tell
