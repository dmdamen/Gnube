# Gnube

Watch and download YouTube videos in a native GNOME app (GTK 4 + libadwaita).

![Searching YouTube](docs/screenshots/search.png)

| Watching | Downloads |
|---|---|
| ![Watching a video](docs/screenshots/video.png) | ![Downloads in progress](docs/screenshots/downloads.png) |

- **Search** YouTube, or paste a link to a video or a channel (`@name` works too).
- **Sort** videos newest first (the default), most viewed first, or unwatched first; videos
  you have opened are marked "Watched".
- **Watch** in the app, up to 1080p. Separate HD video and audio streams play in sync.
- **Download** in any quality YouTube offers (2160p … 144p), or audio only as MP3 or M4A.
  Downloads run two at a time, with progress, speed and time left, and can be cancelled.
- **Library**: downloaded videos play inside Gnube without a connection.
- **Subscriptions** without a Google account: follow channels, see them with their logos,
  and find their newest videos together on the Search page (it uses the channels' public
  RSS feeds). Right-click a channel to unsubscribe.

YouTube itself is handled by [yt-dlp](https://github.com/yt-dlp/yt-dlp), and playback by
GStreamer. Downloading may go against YouTube's terms of service; Gnube is meant for
personal use.

## Running it

Nothing is installed on your computer: Rust, GTK, GStreamer, yt-dlp and ffmpeg all live
in a podman container (`container/Containerfile`, Fedora 45).

```sh
./dev.sh run
```

The window opens on your Wayland session, with sound through PipeWire/PulseAudio.
Downloads go to `~/Videos/Gnube`; subscriptions and the library are kept in
`~/.cache/gnube-dev/home`.

### Installing

```sh
./dev.sh install     # native release build into ~/.local/bin, launcher + icon in the app grid
./dev.sh uninstall   # removes them again
```

The binary is built in the container (Fedora 45, like the host) and uses the host's GTK,
libadwaita and GStreamer. Installed, Gnube keeps its data in the normal places (`~/.local/share`)
and needs `yt-dlp` on `PATH`; `install` warns if it is missing.

YouTube changes often. When searching or playing stops working, refresh yt-dlp:

```sh
./dev.sh update-ytdlp
```

| Keys | Action |
|---|---|
| Ctrl+F / Ctrl+L | Search |
| Ctrl+Space | Play / pause |
| F11 | Fullscreen |
| Ctrl+W / Ctrl+Q | Close |

## Development

```sh
./dev.sh test          # rustfmt, clippy, all tests, fails below 95% line coverage
./dev.sh mutants       # mutation testing (cargo-mutants); --diff for changes since HEAD
./dev.sh check         # test + mutants --diff: run before every commit
./dev.sh quick [name]  # tests without coverage, for red/green loops
./dev.sh screenshots   # drive the app against the real YouTube; PNGs in target/screenshots
./dev.sh shell         # a shell in the container
```

The coverage report is in `target/llvm-cov/html`. Only `main.rs` is left out of it.

### Layout

| Crate | What |
|---|---|
| `crates/gnube-core` | No UI: reading what the user typed, yt-dlp command lines and JSON, picking streams and download qualities, progress lines, the RSS feed, the download queue, SQLite storage. |
| `crates/gnube` | GTK: runs yt-dlp (`gio::Subprocess`), fetches thumbnails and feeds (libsoup), plays streams (GStreamer, `gtk4paintablesink`), the pages. |

### Tests

- `gnube-core` has unit tests, many against output recorded from the real yt-dlp and
  YouTube feeds (`crates/gnube-core/fixtures`, with stream URLs removed).
- `crates/gnube/tests/ui.rs` drives the real windows in a headless Weston compositor.
  `tests/fake-yt-dlp` stands in for yt-dlp, a small local HTTP server stands in for
  YouTube's thumbnail and feed servers, and the test generates its own video files.
- `./dev.sh screenshots` is the end-to-end check against the real YouTube.

## Not done yet

- Live streams cannot be played.
- No captions, playlists, comments or account login.
- Installed natively, Gnube uses the host's yt-dlp, ffmpeg and GStreamer plugins
  (the container has its own for `./dev.sh run`).

## License

GPL-2.0-only. See [LICENSE](LICENSE).
