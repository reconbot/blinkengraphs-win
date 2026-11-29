# Footprint is a feature

A system monitor that costs noticeable CPU, memory or disk distorts what it measures, and it loses the trust of the people it is meant to help. Small size and low overhead are therefore requirements, not later polish.

Targets for x64 with the default config and the Panel closed:
- **CPU:** under 1% of one core.
- **Working set:** under 40 MB.

`tools/footprint` measures the engine plus Meter and Strip drawing for 60 s on Windows CI and posts the result in the job summary.

**Executables have no size target.** The 7 MiB guideline is dropped, now that there are two programs (ADR 0024). CI reports each size. Take a saving that costs no maintenance or complexity, such as a build setting or a dependency the code barely uses. Don't take one that needs custom code, a fork, or a harder build.

To stay near the targets, the release build uses `opt-level = "s"`, `panic = "abort"`, LTO and strip. That brought the exe from 9.4 MB to 6.6 MB, and dropping eframe's wgpu backend had already taken it from 16 MB to 9.4 MB. A new dependency still has to justify its bytes, by this rule.
