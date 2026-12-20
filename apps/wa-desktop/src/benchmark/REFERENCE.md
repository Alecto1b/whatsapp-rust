# Zeus reference and comparison gates

Reference: [Zeus e2d891d](https://github.com/ItIsNotKeshav/Zeus/tree/e2d891dae31529761701bbf7aa117daa915411b0).
Baseline playback: WA Desktop `bf842e3cf84985899642ddd2dffbe65934fa8241`.
Adapted workload, probe and packet-format logic retain the original MIT notice
in `LICENSE-ZEUS-MIT`. For the stock media, retain Zeus's
[`assets/demo/SOURCES.md`](https://github.com/ItIsNotKeshav/Zeus/blob/e2d891dae31529761701bbf7aa117daa915411b0/assets/demo/SOURCES.md).

## Workload

- Read `src/demo/tour/bench.rs` instead of the older counts in the scripts README.
  Keep 61 generated chats (805 rows), plus the same ten stock chats and stock
  picker entries. Use the original 5 JPEGs, copied to 480 distinct paths, 12
  animated picker entries, and the single, shared H.264/AAC MP4 with one thumbnail
  per video message. Preserve the recorded 1280×720 attachment dimensions
  separately from the actual 640×360 video dimensions.
- Core phases begin at 0, 10, 44, 74.6, 92.2, 111.7 and 120.7 seconds.
  The minimize command is at 111.8 seconds and restore is at 121.7.
  The end cue is 161 seconds, owing to the upstream whole-second truncation.
  The 4 scroll sweeps, 50 chat switches, 8 picker rounds and 3 search queries
  use the same cadence and order. Active phase timing excludes intentional
  idle gaps. UI verification must check scroll anchors, the search hits and
  the actual minimized state.
- The Zeus core tour scrolls across thumbnails but never starts playback.
  Do not append a playback phase to the core numbers. A supplementary
  playback tour must run the same media, actions and durations on all three
  builds, and report it separately.
- Compare two or more sequential runs per build in fresh offline profiles.
  Pin machine, OS, display server, scale, virtual display and window size,
  renderer mode, dataset hashes, sampler, sample cadence and configuration.
  Pin the same compiler and release flags for the matched comparison; also
  note Zeus's shipped baseline flags (thin LTO, codegen-units 1, strip).
  Instrument exactly the same benchmark harness on WA's old and new
  playback builds. The ordinary smaller WA demo is not a valid baseline.
- Linux PSS as primary and RSS as secondary, both decimal MB; RSS high
  water is separate from sampled peak PSS. CPU is process time divided by
  wall time (100% is one full core). Report DRM 3D engine data only where
  available. A software-only Xvfb result cannot stand in for a physical
  GPU result. Collect the same startup, frame, open-chat and playback
  timings on all builds or mark the unmatched metrics unavailable.


## Diagnostic report timing (schema 2)

- `phases[].samples[].t` is seconds on the parent sampler's monotonic clock,
  from just before spawning the child to just after a probe returns. It is not
  the child's tour timestamp. The sampler polls the child's marks nominally
  every 250 ms and records a closing reading for each phase when it sees the
  next phase (or the final end mark). The first phase has no opening probe;
  cadence readings are scheduled 2 s apart after observing a phase, but
  sampling delays and off-cadence closing readings can make intervals unequal.
- `phases[].cpu_pct` is process CPU-time delta divided by elapsed sampler
  wall time between the prior phase's last reading and this phase's last
  reading (from the first to the last reading in the first phase). It is not
  an arithmetic mean of the displayed CPU samples. 100% is one full core.
- `avg_mb` is the unweighted mean of all recorded PSS readings. Each
  `phases[].gpu_pct` is the unweighted mean of its non-null process DRM 3D
  readings, including the closing reading when available. Each point is a
  capped 0–100% process counter delta over the probe's own interval between
  pre-fdinfo timestamps, not the elapsed time obtained from the JSON `t`
  fields. A phase with no available reading has null GPU data. This is not an
  elapsed-time-weighted mean or whole-device utilization. Do not compare it
  against a differently aggregated GPU metric.

## Scroll and search blockers

- The timed scroll driver integrates the elapsed interval inside the current
  sweep, like the pinned reference's `src/demo/tour.rs` input builder. A 24 ms
  gap is reported for diagnosis, not used to truncate issued movement.
  We still require the actual extreme row on screen by the scheduled check.
  Iced scroll operations and bounded page restoration differ from the
  reference's injected wheel events; commanded points are not presented frames.

- The photo chat contains both transcript anchors (`bench-photo-000` and
  `bench-last`). Regular demo chat selection starts with 18 messages; only the
  first benchmark redraw opens a full newest window at the 120-message cap.
  This sets up the scroll workload but does not verify viewport visibility.
  Ordinary transcript scroll does not activate the separate **Load older
  messages** button. Reaching the top of the local page is not reaching the
  oldest fixture message, and loading older pages can evict the newest row.
  The benchmark can now replace the page when the active sweep's edge widget
  reports it is shown, retaining at least 40 messages and never exceeding
  the cap. The position adapter measures the same retained row before and
  after replacement, restores its viewport offset when there is room, and
  checks it again before releasing the pending turn. An offline Iced timer drives
  four alternating sweeps at the reference's nominal rate. It pauses movement
  during page turns, caps delayed timer steps instead of catching up, and
  requires the actual oldest/newest fixture row on screen at each reversal.
  These are adapted checks, not reference-equivalent measurements; they do not
  produce the reference runner's success marks. A headless layout test separately
  exercises the actual Iced sensors, selectors and scroll operations on
  both page directions, without loading media or measuring renderer throughput.
- The upstream search stage checks cross-chat message results after typing
  each query. Normal WA Desktop sidebar search still filters chat names and
  previews. In the offline benchmark only, the sidebar instead renders a
  cross-chat body search over the synthetic store, capped at 64 rendered rows.
  The driver feeds characters through the normal input reducer rather than OS
  key events. It checks focus, the results heading, and the first result's
  widget bounds. These are layout observations, not display presentation or
  evidence that normal-account global message search is implemented.
- Keep exploratory runs distinct from matched comparisons. A tour can finish
  its UI cue sequence and still produce an invalid timing report when required
  frame marks are missing. The startup mark measures observation of the
  tour-start event, not the first displayed frame. Do not substitute redraw
  events or widget bounds for display presentation acknowledgements.

## Media migration gates

- Zeus pins its MP4 reader at `35560e94f5e871a2b2d88bfe964013b39af131e8`
  to handle an AVC configuration box preceded by pixel-aspect metadata.
  OpenH264 0.9.10 decoded all 96 frames of the original launch fixture in
  an isolated test with that demuxer, with no FFmpeg call. That is not yet
  hooked into the application.
- Zeus uses Symphonia 0.5.5 AAC decoding over MP4 samples, not that
  version's ISO MP4 demuxer (misreads some WhatsApp AAC containers).
  Exercise WhatsApp-style AAC/PS/SBR, voice and general audio fixtures
  before deciding on 0.6.x. Decode/resample on the existing worker, not the
  Iced event loop. Keep bounded queues, presentation timestamps,
  cancellation and stale-session protection.
- Iced immutable image handles are cache keys; giving different bytes the
  same handle ID is not texture reuse. A GPU path needs persistent texture
  storage and updates, with a separate supported software path. Open in
  system player only for supported policy and codec fallback; never export
  View Once or treat corruption as a request to launch another player.
- Do not remove FFmpeg while any path depends on it. On WA Desktop the
  dependency extends to video probes/thumbnail, general audio, Ogg Opus
  voice recording and V4L2 camera snapshots. Verify them all, including
  seek, speed, mute, non-monotonic decode vs presentation order, media
  replacement, truncation, and cleanup during rapid switching or shutdown.
