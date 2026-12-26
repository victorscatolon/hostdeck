# Measured performance

Release build on 2026-12-24. Windows 11, Ryzen 7 9800X3D, 32 GB, GeForce RTX 4060, WebView2 159. The machine was in use by
other processes. To repeat: `dev/e2e.mjs` for the app (how to build for it is in [development.md](development.md#end-to-end))
and, for the databases, `cargo test --release -p portopus-db --test throughput -- --ignored --nocapture`.

The targets are for a release build. When a change affects one of these numbers, measure again and record the result here,
even if it misses the target.

| Metric | Target | Measured | |
|---|---|---|---|
| Startup until the screen is usable | < 1 s | 0.44 to 0.73 s; 1.2 s with the machine loaded | met under normal conditions |
| First start with a new WebView profile | < 1 s | 0.6 to 2.2 s | **not always met** |
| Idle memory, with the WebView | < 200 MB | 82 to 94 MB (7 processes) | met |
| Installer | < 20 MB | 27.7 MB (26.5 MiB) with the dashboards and the API client; 20.7 MB with only the dashboards, 16.4 MB before both | over, accepted for the two modules |
| Grid scrolling, 100 thousand rows | 60 fps | 117 to 213 fps; p99 from 5.6 to 80 ms | met; see below |
| Idle CPU | close to 0% | 0.2 to 1.6% of one core | met |

- **Stutters in the grid.** In some runs, 5 to 9% of the frames went over 18 ms; in others, at most 1 in a thousand. The
  trace of a good run shows no long work by the app, and the bad ones had no long task. The likely cause is competition for
  CPU and GPU with other programs, but no bad run was captured in a trace. `TRACE=file.json` in `dev/e2e.mjs` records one.
- With the 100 thousand rows loaded the app uses 180 to 330 MB. Loading took 0.8 to 1.4 s.
- 20 MB of terminal output (WebGL): 2 to 6 s, depending on the machine's load.
- Databases, 1 million rows (about 200 MB) with a peak of 18 MB in the process: reading 218 thousand (PostgreSQL), 432
  thousand (MySQL) and 766 thousand rows/s (SQLite). CSV import runs at 18 to 19 thousand rows/s in PostgreSQL and MySQL.
- Notes, 10 thousand synthetic ones (48 MB), measured in the core with other programs running: 1.6 s from unlocking to the
  first tree, in the background; search 24 to 334 ms; saving 5 to 25 ms; renaming with 18 notes to rewrite 110 ms; graph
  231 ms; base 512 ms. Importing 2 thousand notes takes 4.5 s and exporting them 2.5 s.
- API client (`dev/e2e-api.mjs`, 2026-12-25): 5 thousand requests import in 0.9 s, their tree is read in 0.15 s, and finding and
  opening one from the palette takes 0.3 s. A response of 50 MB from this computer is shown in about 140 ms,
  and the longest frame took 11 ms; 38 ms in another run, with the machine loaded.

- Remote desktops (`dev/e2e-remote.mjs`, 2026-12-25), with every pixel changing in every frame and the processor above 80% with
  other programs. Target: 30 fps at 1920x1080. Two runs:

  | Picture | Frames per second | Longest pause of the interface |
  |---|---|---|
  | 1920x1080, a pattern that compresses well | 61 to 62 | 11 to 13 ms |
  | 1920x1080, noise, which does not compress | 21 to 34, **not always met** | 14 to 20 ms |
  | 3840x2160, a pattern that compresses well | 23 to 30 | 31 to 40 ms |
  | A piece of 480x270 | 62 | 8 to 13 ms |

  Real desktops are between the pattern and the noise, and rarely change whole. Before the frames were compressed, the first
  line was 26 to 28 fps.

WKWebView (macOS) and WebKitGTK (Linux) have not been measured yet.
