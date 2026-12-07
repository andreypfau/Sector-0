# Sector-0 Radio Station 88.0 MHz Playlist Directory

Drop custom audio tracks directly into this folder to broadcast them on 88.0 MHz:

  Supported formats: .mp3, .ogg (Vorbis), .wav, .flac
  Location:          radio_stations/88.0/

Audio files inside radio_stations/ are ignored by git (.gitignore).
The server automatically decodes, resamples to 16 kHz mono, normalizes to -3 dBFS,
and shuffles all valid tracks without repeating back-to-back.
If this folder contains no valid audio tracks, 88.0 MHz broadcasts the fallback radio beacon.

To reload tracks on a running server without restarting, run in-game or from console:
  /s0 radio reload
