Live Wallpaper (Windows)

This app uses a single Media Foundation player and mirrors it across monitors with DWM thumbnails.
That is why RAM usage stays much lower now: only one video decoder and one set of frame buffers
is active, and DWM just composites the same source window onto each display.


Build and run:
  cargo run --release
