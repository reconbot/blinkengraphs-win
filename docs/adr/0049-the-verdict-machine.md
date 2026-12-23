# The Verdict is a state machine

Spec 14 puts the Verdict in one state: Off, Paused, Offline, Checking or Judged (`rules/verdict-state.md`). `verdict::Machine` holds that state and the `Settler`; the rules in `explain` now assume a network path and measurements.

- **Resting, asleep or in the Wake Delay,** no tick runs, so the engine shows Paused when measuring stops and at a launch. The last Verdict used to stay up until the first tick after.
- **Evidence** is a Gateway or Internet result from after the last Pause, change of followed Link, or return of the path, or Windows reporting a captive network.
- **A wall clock set back** would put every new Round before that moment, so a moment in the future is ignored.
- **Paused and Checking draw in weak text,** and the Verdict Menu Icon draws uncolored then: green would claim a network nobody has measured.
