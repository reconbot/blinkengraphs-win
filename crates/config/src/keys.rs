//! Settings by dotted key, as `blinkengraphs set --appearance.theme.dark=dracula` and `get` use them:
//! a path through the config's TOML, with numbers indexing arrays (`groups.0.enabled`).

use crate::Config;
pub use toml::Value;

impl Config {
    /// This config with each `key=value` set and each key in `reset` back to its default.
    /// A value takes the type of the one it replaces: `true` stays a bool where a bool was,
    /// and stays text where text was. A key that isn't a setting, or a value the setting
    /// can't hold, is an error and nothing changes.
    pub fn with(&self, set: &[(String, String)], reset: &[String]) -> Result<Config, String> {
        let mut tree = self.tree();
        let defaults = Config::default().tree();
        for key in reset {
            if lookup(&defaults, key).is_none() && lookup(&tree, key).is_none() {
                return Err(format!("{key} isn't a setting"));
            }
            let d = lookup(&defaults, key).cloned();
            match d {
                Some(v) => *slot(&mut tree, key)? = v,
                // A setting with no default value (such as the dragged Panel height).
                None => remove(&mut tree, key)?,
            }
        }
        for (key, raw) in set {
            let old = lookup(&tree, key).cloned();
            let new = parse(raw, old.as_ref()).map_err(|e| format!("{key}: {e}"))?;
            *slot(&mut tree, key)? = new;
        }
        let text = toml::to_string(&tree).map_err(|e| e.to_string())?;
        let next = Config::parse(&text).map_err(|e| e.message().to_string())?;
        // serde(default) drops unknown keys and fills missing ones, so check each landed.
        let back = next.tree();
        for (key, _) in set {
            if lookup(&back, key) != lookup(&tree, key) {
                return Err(format!("{key} isn't a setting, or can't hold that value"));
            }
        }
        Ok(next)
    }

    /// The value at `key`, or the whole config for an empty key.
    pub fn get(&self, key: &str) -> Result<Value, String> {
        let tree = self.tree();
        if key.is_empty() {
            return Ok(tree);
        }
        lookup(&tree, key)
            .cloned()
            .ok_or_else(|| format!("{key} isn't set; `blinkengraphs get` lists every setting"))
    }

    fn tree(&self) -> Value {
        Value::try_from(self).expect("config serializes")
    }
}

fn parts(key: &str) -> impl Iterator<Item = &str> {
    key.split('.')
}

fn lookup<'a>(mut v: &'a Value, key: &str) -> Option<&'a Value> {
    for p in parts(key) {
        v = match v {
            Value::Table(t) => t.get(p)?,
            Value::Array(a) => a.get(p.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(v)
}

/// The place for `key`, creating its last table entry if missing.
fn slot<'a>(mut v: &'a mut Value, key: &str) -> Result<&'a mut Value, String> {
    for p in parts(key) {
        v = match v {
            Value::Table(t) => t
                .entry(p.to_string())
                .or_insert(Value::Table(Default::default())),
            Value::Array(a) => {
                let i: usize = p
                    .parse()
                    .map_err(|_| format!("{key}: {p} isn't an index"))?;
                let n = a.len();
                a.get_mut(i)
                    .ok_or_else(|| format!("{key}: index {i} is past the {n} there are"))?
            }
            _ => return Err(format!("{key} isn't a setting")),
        };
    }
    Ok(v)
}

fn remove(v: &mut Value, key: &str) -> Result<(), String> {
    let (parent, last) = key.rsplit_once('.').unwrap_or(("", key));
    let t = if parent.is_empty() {
        v
    } else {
        slot(v, parent)?
    };
    match t {
        Value::Table(t) => {
            t.remove(last);
            Ok(())
        }
        _ => Err(format!("{key} isn't a setting")),
    }
}

fn parse(raw: &str, like: Option<&Value>) -> Result<Value, String> {
    let literal = || {
        toml::from_str::<toml::Table>(&format!("v = {raw}"))
            .ok()
            .and_then(|mut t| t.remove("v"))
    };
    Ok(match like {
        Some(Value::String(_)) => Value::String(raw.to_string()),
        Some(Value::Boolean(_)) => Value::Boolean(match raw {
            "true" | "on" | "yes" => true,
            "false" | "off" | "no" => false,
            _ => return Err(format!("{raw} isn't true or false")),
        }),
        Some(Value::Integer(_)) => Value::Integer(
            raw.parse()
                .map_err(|_| format!("{raw} isn't a whole number"))?,
        ),
        Some(Value::Float(_)) => {
            Value::Float(raw.parse().map_err(|_| format!("{raw} isn't a number"))?)
        }
        Some(_) => literal().ok_or_else(|| format!("{raw} isn't a TOML value"))?,
        None => literal().unwrap_or_else(|| Value::String(raw.to_string())),
    })
}

/// A value as `get` prints it: text bare, everything else as TOML.
pub fn show(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Table(_) => toml::to_string_pretty(v).unwrap_or_default(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(c: &Config, kv: &[(&str, &str)]) -> Result<Config, String> {
        let kv: Vec<(String, String)> = kv
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        c.with(&kv, &[])
    }

    #[test]
    fn sets_by_dotted_key_keeping_the_type() {
        let c = Config::default();
        let n = set(
            &c,
            &[
                ("appearance.theme.dark", "dracula"),
                ("pause_when_idle", "false"),
                ("history.archive_days", "30"),
                ("groups.0.enabled", "off"),
                ("hotkey", "Ctrl+Alt+K"),
            ],
        )
        .unwrap();
        assert_eq!(n.appearance.theme.dark, palette::Preset::Dracula);
        assert_eq!(n.appearance.theme.light, palette::Preset::Default);
        assert!(!n.pause_when_idle);
        assert_eq!(n.history.archive_days, 30);
        assert!(!n.groups[0].enabled);
        assert_eq!(n.hotkey, "Ctrl+Alt+K");
        assert_eq!(c, Config::default(), "the original is untouched");
    }

    #[test]
    fn sets_an_unset_optional_setting() {
        let n = set(&Config::default(), &[("panel_height", "700.0")]).unwrap();
        assert_eq!(n.panel_height, Some(700.0));
        let back = n.with(&[], &["panel_height".into()]).unwrap();
        assert_eq!(back.panel_height, None);
    }

    #[test]
    fn refuses_unknown_keys_and_bad_values() {
        let c = Config::default();
        assert!(set(&c, &[("apperance.theme.dark", "dracula")]).is_err());
        assert!(set(&c, &[("appearance.theme.dark", "plaid")]).is_err());
        assert!(set(&c, &[("pause_when_idle", "maybe")]).is_err());
        assert!(set(&c, &[("history.archive_days", "many")]).is_err());
        assert!(set(&c, &[("groups.9.enabled", "true")]).is_err());
        assert!(c.with(&[], &["nonsense".into()]).is_err());
    }

    #[test]
    fn resets_to_the_default() {
        let n = set(&Config::default(), &[("updates.prereleases", "true")]).unwrap();
        assert!(n.updates.prereleases);
        let back = n.with(&[], &["updates.prereleases".into()]).unwrap();
        assert!(!back.updates.prereleases);
        let all = n.with(&[], &["updates".into()]).unwrap();
        assert_eq!(all.updates, crate::Updates::default());
    }

    #[test]
    fn gets_a_value_or_everything() {
        let c = Config::default();
        assert_eq!(show(&c.get("updates.check").unwrap()), "true");
        assert_eq!(show(&c.get("hotkey").unwrap()), "Ctrl+Alt+B");
        assert!(show(&c.get("").unwrap()).contains("[updates]"));
        assert!(c.get("nope").is_err());
    }
}
