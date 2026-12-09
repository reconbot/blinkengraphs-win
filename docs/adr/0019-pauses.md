# Pauses: suspend, idle rest, kills and missed sleeps

Spec 5.0.0 makes time not measured a Pause, never loss, and drops any Round a Pause cuts (`rules/history.md`, Pauses). Windows records one in each of these cases:

- **Suspend and resume.** `RegisterSuspendResumeNotification` with a callback sends `Command::Suspend` and `Command::Resume` to the engine. The engine needs no window and no UI thread. Registering also opts the app into Modern Standby's suspend notice. The Pause ends on `PBT_APMRESUMEAUTOMATIC`, which Windows sends on every resume (research 07 §1).
- **Idle rest.** Display off, lock or screen saver already stopped the Prober. Now that rest is also a Pause. The `pause_when_idle` Setting keeps its default, on, so the app behaves as before.
- **Shutdown.** Quit begins a Pause, and the next launch ends it.
- **Kill.** The next launch opens a Pause from the second after the newest record on disk. A record is a result, or the mark every Raw write also stores (`mark` table, one row). So a stretch with nothing to record, as while Offline, is not swallowed (spec gap 3).
- **First launch.** With nothing in Raw, History opens with a Pause from the launch to the settle time after it, so the Verdict says "Resuming measurements" rather than all clear before any Probe has stats (spec gap 4).
- **A sleep with no notice,** such as a critical suspend. Every engine tick reads `QueryInterruptTime − QueryUnbiasedInterruptTime`, the time asleep since boot. A jump of more than 1 s becomes a Pause from the previous tick. So does a wall-clock gap of 2 s or more between ticks, which come every 250 ms at most: under Modern Standby the unbiased clock keeps running, and a minute asleep reads as about 2 s (research 08 §5). A hang that long also becomes a Pause. A resume that the app was told about resets the reading, so the same sleep is not counted twice.
- **Wake Delay** (spec 10.1.0, `rules/history.md`). After a resume, a sleep with no notice, or a launch at sign-in, the engine measures nothing for `history.wake_delay_s` (10 s). The Prober stays paused and no Sample is taken. The Pause ends when the delay does, with no settle time after it. A launch at sign-in is one the `Run` value starts: it passes `--at-sign-in` (ADR 0041). If the machine is resting when the delay ends, the Pause runs on until the rest ends, then the settle time.
- **Cut Rounds.** The Prober sends each Round whole, with its start and end, and the engine drops a Round that `history::pause::cut` says a Pause touched.

**The settle time is 2 s** (after idle rest, and after a launch by hand), set in `defaults.override.json` `history.settle_s`. It matches the spec vectors' example. On Wi-Fi through a Tailscale exit node, the first reply came 0.5–1.3 s after wake (research 08 §5), so 2 s holds. Ethernet is not yet measured. The Pause ends at a fixed time after resume, not when the network signals it is back, because the spec defines it that way.

**Meters draw one column a second,** so a Pause shows as empty columns. The Latency Meter ends a timeout plus a second before now, because the newest Rounds may still be waiting for replies.
