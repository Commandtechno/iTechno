-- The Music library is the only record of what is synced: a track's comment holds its Spotify URI, and so does a
-- playlist's description. Bulk property reads fail on an empty list, hence the counts.
on run argv
	set AppleScript's text item delimiters to linefeed
	set command to item 1 of argv
	if command is "library" then return library()
	if command is "add" then
		set details to items 2 thru -1 of argv
		return addTrack(details)
	end if
	if command is "mirror" then
		set wanted to {}
		if (count of argv) > 3 then set wanted to items 4 thru -1 of argv
		return mirror(item 2 of argv, item 3 of argv, wanted)
	end if
end run

-- Persistent IDs of the synced tracks, then their comments in the same order, one per line.
on library()
	tell application "Music"
		if (count of (tracks of library playlist 1 whose comment starts with "spotify:")) is 0 then return ""
		set ids to persistent ID of (tracks of library playlist 1 whose comment starts with "spotify:")
		set uris to comment of (tracks of library playlist 1 whose comment starts with "spotify:")
	end tell
	return (ids & uris) as text
end library

-- Returns the new track's persistent ID and where its file ended up. Without a cover, the path of that is empty.
on addTrack({uri, audioPath, coverPath, title, artistName, albumName, albumArtist, releaseYear, trackNumber, discNumber})
	set audioFile to POSIX file audioPath as alias
	if coverPath is not "" then set cover to read (POSIX file coverPath as alias) as picture
	tell application "Music"
		set t to add audioFile
		try
			-- Music refuses changes with a "Parameter error" for a moment, while it is still importing the file
			repeat with attempt from 1 to 50
				try
					set name of t to title
					exit repeat
				on error message
					if attempt is 50 then error message
					delay 0.2
				end try
			end repeat
			set artist of t to artistName
			set album of t to albumName
			set album artist of t to albumArtist
			if uri starts with "spotify:episode:" then
				-- Music has no podcasts of its own, so this is as close as it gets. The date is in the file already
				set genre of t to "Podcast"
				set bookmarkable of t to true
				set shufflable of t to false
			else
				set year of t to releaseYear as integer
				set track number of t to trackNumber as integer
				set disc number of t to discNumber as integer
			end if
			if coverPath is not "" then set data of artwork 1 of t to cover
			-- last: this is what makes the track count as synced
			set comment of t to uri
			set trackID to persistent ID of t
			set audioFile to location of t
		on error message
			delete t
			error message
		end try
	end tell
	return trackID & linefeed & POSIX path of audioFile
end addTrack

-- Makes the playlist hold exactly these tracks, in this order. Leaves it alone when it already does.
on mirror(uri, title, wanted)
	tell application "Music"
		if (count of (user playlists whose description is uri)) is 0 then
			set p to make new user playlist with properties {name:title, description:uri}
		else
			set p to first user playlist whose description is uri
			if name of p is not title then set name of p to title
		end if
		set current to {}
		if (count of tracks of p) > 0 then set current to persistent ID of tracks of p
		if current is wanted then return
		-- on a user playlist this only takes the tracks off it, they stay in the library
		if (count of current) > 0 then delete tracks of p
		repeat with trackID in wanted
			duplicate (first track of library playlist 1 whose persistent ID is (contents of trackID)) to p
		end repeat
	end tell
end mirror
