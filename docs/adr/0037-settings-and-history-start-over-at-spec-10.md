# Settings and History start over at spec 10.0.0

Spec 10.0.0 makes a Probe a URL, and that URL its identity and its History key (`<url>#<series>`). A 9.x config.toml names Targets, Readouts and per-group Kinds that have no one-to-one URL: a bare host could be `icmp://`, `tcp://` or `https://`, and a Readout picked series by the old Probe names. Migrating would mean guessing, and a wrong guess silently measures something the user didn't ask for.

So the upgrade starts over instead:

- `config.toml` carries `schema = 10`. One with an older schema, or none, is renamed to `config.pre-10.toml` and the defaults are written (`config::Config::load` returns `Loaded::Reset`).
- History moves to `history-10.db`. The old `history.db` and its `-wal` and `-shm` files are deleted at start (`config::remove_old_history`), since nothing reads them and they can hold weeks of data.
- The Panel says so once: settings started over, History started again, and where the old settings are.

A later schema change can migrate; this one couldn't without guessing.
